//! The pool-thread side of a feed: what handles each frame (`Handler`).

use std::sync::{atomic::Ordering, Arc, Mutex};

use super::{frame_fit, Fit, Shared};
use crate::{
    backdrop::{
        anim::probe::LandingProbe,
        capture::{lock, D3d, FrameView, LocalRect, Reader, RetainedFrame},
        frame::BackdropFrame,
        gate::{
            gate_drops, gateable, remember, skips_probe, ChangeGate, Due, Event, Recheck, Seen,
            WaitHandle,
        },
        geometry::{valid_rect, Region},
        share::{fill_off_monitor, plan_copies, CopyOp, SharedRing, Written},
        source::{SourceCounters, Wake},
        tap::{FrameTap, TapFrame},
        timer::TimerHandle,
    },
    clock::qpc_100ns,
    monitor::MonitorInfo,
};

/// Owns the pool-thread side: everything the per-frame closure touches.
pub(super) struct Handler {
    pub(super) shared: Arc<Shared>,
    pub(super) counters: Arc<SourceCounters>,
    pub(super) wake: Wake,
    pub(super) monitor: MonitorInfo,
    pub(super) reader: Reader,
    pub(super) published: u64,
    /// The copy plan of the GPU path for the region it was made for.
    pub(super) plan: Option<(Region, Vec<CopyOp>)>,
    pub(super) tap: Option<Arc<dyn FrameTap>>,
    /// The pixel gate is on.
    pub(super) pixel_gate: bool,
    /// Made when the first frame of a size arrives; `None` before and when the device refused it.
    pub(super) gate: Option<ChangeGate>,
    /// The frame size the device refused a gate for (not asked again).
    pub(super) gate_refused: Option<(u32, u32)>,
    /// What the frame last published looked like and for which region.
    pub(super) last_seen: Option<Seen>,
    /// When (frame timestamp) and for which region the last check said "same pixels", while no frame was published
    /// since: frames inside `recheck_100ns` of it are dropped unchecked ([`skips_probe`]).
    pub(super) quiet: Option<(i64, Region)>,
    /// `MirrorOptions::pixel_recheck` in 100 ns units.
    pub(super) recheck_100ns: i64,
    /// The tracker's landing probe, fed the time of every frame.
    pub(super) probe: Option<Arc<LandingProbe>>,
    /// Set when the feed stops: ends the gate's wait for the GPU and the handling of frames still to come.
    pub(super) stop: Arc<Event>,
    /// The capture device, for the timer's callback (the pool thread gets it from the session).
    pub(super) d3d: D3d,
    /// What describes the frame kept in `kept_texture` (see [`Handler::hold_skipped`]).
    pub(super) held: Recheck<Held>,
    /// The newest frame that was dropped unchecked, still pinned in the capture pool.
    pub(super) kept: Kept<RetainedFrame>,
    /// Arms the one-shot timer for `held`; `None` when no timer could be made (a frame is then never dropped unchecked).
    pub(super) timer: Option<TimerHandle>,
    /// The newest frame the ring had no slot for, with what describes it ([`Blocked`]).
    pub(super) blocked: Blocked<(RetainedFrame, Held)>,
    /// Arms the wait on fence B for `blocked`; `None` when no wait could be made (such a frame is dropped).
    pub(super) slot_wait: Option<WaitHandle>,
}

/// The newest of the things that were dropped unchecked: a newer one releases the older one at once, so a quiet spell
/// pins at most one buffer of the capture pool.
pub(super) struct Kept<T>(Option<T>);

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T> Kept<T> {
    /// Keeps `newest`; the one kept before is released.
    pub(super) fn hold(&mut self, newest: T) {
        self.0 = Some(newest);
    }

    /// The kept one, for the check at the end of the quiet spell.
    pub(super) fn take(&mut self) -> Option<T> {
        self.0.take()
    }

    /// Releases the kept one.
    pub(super) fn release(&mut self) {
        self.0 = None;
    }
}

/// The newest frame the ring had no slot for: kept, pinned in the capture pool, until fence B frees a slot. A newer frame
/// replaces it and releases the older one at once, so the wait pins at most one buffer of the pool.
///
/// The ring never waits on the GPU: with the glass holding one slot and the others still waiting for its reads, a frame is
/// dropped. When that frame was the last of a change, nothing would ever show it. So the feed keeps it and asks fence B
/// to wake it ([`SharedRing::notify_slot_free`]) at the value the free slots wait for ([`Written::NoSlot`]); the wake
/// writes the frame again. Pure: the feed does the fence and the pixels.
pub(super) struct Blocked<T> {
    frame: Option<T>,
    /// A wait is armed (or its callback is on its way): it will find the newest kept frame.
    armed: bool,
}

impl<T> Default for Blocked<T> {
    fn default() -> Self {
        Self {
            frame: None,
            armed: false,
        }
    }
}

impl<T> Blocked<T> {
    /// A frame found no slot: keep it (an older one is released). True when the caller arms the wait now; false when
    /// one is armed already (its wake finds this frame).
    pub(super) fn hold(&mut self, newest: T) -> bool {
        self.frame = Some(newest);
        !std::mem::replace(&mut self.armed, true)
    }

    /// The wait fired: the kept frame, to write now. `None` when a newer frame went through meanwhile.
    pub(super) fn on_ready(&mut self) -> Option<T> {
        self.armed = false;
        self.frame.take()
    }

    /// A newer frame is handled on its own, or the feed restarts: the kept frame is stale. A wait that is armed fires
    /// and finds nothing.
    pub(super) fn clear(&mut self) {
        self.frame = None;
    }

    /// The wait could not be armed: the frame is lost.
    pub(super) fn unarmed(&mut self) {
        self.frame = None;
        self.armed = false;
    }

    /// A frame is kept.
    #[cfg(test)]
    pub(super) fn is_held(&self) -> bool {
        self.frame.is_some()
    }
}

/// A frame that was dropped unchecked and is kept ([`Recheck`]): the pixels are in `Handler::kept`. Also what a frame
/// kept for a slot ([`Blocked`]) is described by.
#[derive(Clone, Copy)]
pub(super) struct Held {
    pub(super) time: i64,
    pub(super) region: Region,
    pub(super) size: (u32, u32),
    /// The ring epoch the frame arrived in: after a pause (a new epoch) it is stale.
    pub(super) epoch: u64,
}

/// The kept frame can still be published: the session is live, no pause (a new `epoch`) or resume (`restart`) came after
/// it, the glass still asks for the region it was taken for, and its size is that region's.
pub(super) fn held_is_current(
    held: &Held,
    epoch: u64,
    live: bool,
    region: Region,
    restart: bool,
) -> bool {
    live && epoch == held.epoch
        && held.region == region
        && !restart
        && frame_fit(held.size, held.size, region) == Fit::Fits
}

/// The handler behind the mutex that the pool thread and the timer's thread share.
pub(super) struct HandlerCell(pub(super) Mutex<Handler>);

// SAFETY: the same as `capture::StateCell`: every access goes through the mutex, and the D3D11 device it holds is
// created multithread protected.
unsafe impl Send for HandlerCell {}
// SAFETY: as above.
unsafe impl Sync for HandlerCell {}

impl Handler {
    /// What the frame looks like when reduced ([`ChangeGate`]); `None` when the gate is off, the frame is too big
    /// for it, a tap wants the pixels of every frame, or the GPU refused the reduction.
    fn probe(&mut self, d3d: &D3d, frame: &FrameView, region: Region) -> Option<Seen> {
        if !self.pixel_gate || self.tapping() || !gateable(frame.size.0, frame.size.1) {
            return None;
        }
        if self.gate.as_ref().map(ChangeGate::size) != Some(frame.size) {
            if self.gate_refused == Some(frame.size) {
                return None;
            }
            self.gate = ChangeGate::new(d3d, frame.size.0, frame.size.1);
            if self.gate.is_none() {
                self.gate_refused = Some(frame.size);
                return None;
            }
        }
        // Only the part on the monitor counts: the rest of the region is the repeated edge in what the glass shows.
        let valid = valid_rect(region, &self.monitor);
        self.gate
            .as_ref()?
            .probe(d3d, &frame.texture, region, valid, &self.stop)
    }

    pub(super) fn on_frame(&mut self, d3d: &D3d, frame: &FrameView) {
        // The feed is stopping (its owner waits for this call): handle nothing more.
        if self.stop.is_set() {
            return;
        }
        let (ring, epoch, live) = {
            let t = lock(&self.shared.target);
            (t.ring.clone(), t.epoch, t.live)
        };
        // A parked session (no thumbnails behind the mirror), or one waiting for its window to take its size: a frame
        // that was already on its way is of no use.
        if !live {
            self.counters.parked_frames.fetch_add(1, Ordering::Relaxed);
            return;
        }
        if self.shared.restart.swap(false, Ordering::Acquire) {
            self.published = 0;
            self.last_seen = None;
            self.quiet = None;
            self.drop_held();
        }
        self.counters.os_frames.fetch_add(1, Ordering::Relaxed);
        self.counters
            .skipped
            .fetch_add(u64::from(frame.skipped_before), Ordering::Relaxed);
        // Before the dirty, fit and change checks: a frame dropped below still has a valid time.
        if let Some(probe) = &self.probe {
            probe.on_frame(frame.time, frame.skipped_before);
        }
        let region = *lock(&self.shared.region);
        let first = self.published == 0;
        // The glass did not show the frame published last: it is not what the next frame is compared with.
        if self.shared.forget.swap(false, Ordering::Acquire) {
            self.last_seen = None;
            self.quiet = None;
        }
        // Before the first-frame and gate logic: a frame of a window that has not taken its size yet is not "the first".
        let fit = frame_fit(frame.size, frame.content, region);
        if fit != Fit::Fits {
            self.counters.size_mismatch.fetch_add(1, Ordering::Relaxed);
        }
        if fit == Fit::WrongContent || (fit == Fit::WrongBuffer && ring.is_some()) {
            return;
        }
        if frame.dirty_count == Some(0) && !first && !self.tapping() {
            self.counters.clean.fetch_add(1, Ordering::Relaxed);
            return;
        }
        match ring {
            Some(ring) if fit == Fit::Fits => {
                // DWM reports a whole thumbnail as dirty when the window behind changes anywhere: look at
                // the pixels of the region before a frame is published and the glass redraws.
                // A check said "same pixels" a moment ago: drop the frame unchecked until the recheck interval is over.
                // The capture sends frames only on change, so the dropped frame is kept and checked when the
                // interval is over, unless a newer frame is checked first.
                if skips_probe(
                    self.quiet,
                    frame.time,
                    region,
                    first,
                    self.tapping(),
                    self.recheck_100ns,
                ) && self.hold_skipped(frame, region, epoch)
                {
                    self.counters.clean.fetch_add(1, Ordering::Relaxed);
                    self.counters
                        .recheck_skipped
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
                // This frame shows newer pixels than the one that was kept.
                self.drop_held();
                if let Some(until) = self.check_and_publish(d3d, frame, &ring, epoch, region, first)
                {
                    let held = Held {
                        time: frame.time,
                        region,
                        size: frame.size,
                        epoch,
                    };
                    self.keep_blocked(frame.retain(), held, &ring, until);
                }
            }
            // The ring's textures have the size of the region: a frame of another size cannot be
            // copied into them.
            Some(_) => {}
            None => self.on_frame_cpu(d3d, frame, region),
        }
    }

    /// The pixel check and, unless the frame shows the picture published last, the publish. `Some(until)` when the frame
    /// found no slot in the ring: it is to be written again once fence B has reached `until` ([`Written::NoSlot`]).
    fn check_and_publish(
        &mut self,
        d3d: &D3d,
        frame: &FrameView,
        ring: &Arc<SharedRing>,
        epoch: u64,
        region: Region,
        first: bool,
    ) -> Option<u64> {
        let seen = self.probe(d3d, frame, region);
        if gate_drops(
            seen.as_ref(),
            self.last_seen.as_ref(),
            first,
            self.tapping(),
        ) {
            self.counters.clean.fetch_add(1, Ordering::Relaxed);
            self.counters.unchanged.fetch_add(1, Ordering::Relaxed);
            self.quiet = Some((frame.time, region));
            self.recycle(seen);
            return None;
        }
        // Changed, not reduced, or the first frame: every frame is checked until the next "same pixels".
        self.quiet = None;
        let before = self.published;
        let blocked = self.on_frame_gpu(d3d, frame, ring, epoch, region);
        // Only a frame that was published is what the glass shows.
        let (keep, spare) = remember(self.published != before, seen, self.last_seen.take());
        self.last_seen = keep;
        self.recycle(spare);
        blocked
    }

    /// Keeps the frame that found no slot and has fence B wake the handler at `until`. A frame that cannot be kept (a
    /// view that is not a capture frame, no wait) is dropped.
    fn keep_blocked(
        &mut self,
        retained: Option<RetainedFrame>,
        held: Held,
        ring: &SharedRing,
        until: u64,
    ) {
        let (Some(wait), Some(retained)) = (self.slot_wait, retained) else {
            return;
        };
        if !self.blocked.hold((retained, held)) {
            return;
        }
        // Armed before the fence is asked: an event that is signalled at once still runs the callback. `until` is noted
        // as registered on the event: it is not closed before fence B is past it, whatever happens to the wait.
        if !wait.arm_for(until, |event| ring.notify_slot_free(until, event)) {
            self.blocked.unarmed();
        }
    }

    /// Fence B reached the value a slot waited for (a pool thread): write the frame that found none, as if it had just
    /// arrived, unless a newer frame went through meanwhile.
    pub(super) fn on_slot_free(&mut self) {
        if self.stop.is_set() {
            return;
        }
        let Some((kept, held)) = self.blocked.on_ready() else {
            return;
        };
        self.publish_kept(held, Some(kept));
    }

    /// Hands a picture that is not needed any more back to the gate, which reuses its texel buffer.
    fn recycle(&self, seen: Option<Seen>) {
        if let (Some(seen), Some(gate)) = (seen, &self.gate) {
            gate.recycle(seen);
        }
    }

    /// Keeps a frame that is about to be dropped unchecked and arms the timer for the end of the quiet spell. `false`
    /// when it could not (no timer, the frame is gone): the frame must then be checked like any other.
    ///
    /// The frame itself is kept ([`FrameView::retain`]), not a copy: a copy would cost a region-sized `CopyResource` for
    /// every dropped frame (about nine in ten capture frames are). A newer dropped frame replaces it and releases the
    /// older one at once, so the quiet spell pins at most one buffer of the pool (it has [`super::POOL_BUFFERS`]: one
    /// more than the handler and DWM need), and the check at its end sees the newest frame's pixels.
    fn hold_skipped(&mut self, frame: &FrameView, region: Region, epoch: u64) -> bool {
        let (Some(timer), Some((quiet_at, _))) = (self.timer, self.quiet) else {
            return false;
        };
        let Some(retained) = frame.retain() else {
            return false;
        };
        self.kept.hold(retained);
        let deadline = quiet_at.saturating_add(self.recheck_100ns);
        let held = Held {
            time: frame.time,
            region,
            size: frame.size,
            epoch,
        };
        if let Some(delay) = self.held.on_skip(held, deadline, qpc_100ns()) {
            timer.arm(delay);
        }
        true
    }

    /// The kept frames (if any) are stale: forget them and cancel the timer.
    fn drop_held(&mut self) {
        // Their buffers go back to the pool.
        self.kept.release();
        self.blocked.clear();
        if self.held.on_frame() {
            if let Some(timer) = self.timer {
                timer.disarm();
            }
        }
    }

    /// The timer fired (a pool thread): the kept frame has had its interval, check it and publish it like a frame that
    /// just arrived.
    pub(super) fn on_deadline(&mut self) {
        if self.stop.is_set() {
            return;
        }
        let held = match self.held.on_deadline(qpc_100ns()) {
            Due::Nothing => return,
            Due::Wait(delay) => {
                if let Some(timer) = self.timer {
                    timer.arm(delay);
                }
                return;
            }
            Due::Check(held) => held,
        };
        // The kept frame is checked (or found stale) below: held until the check is over, then its buffer goes back.
        let kept = self.kept.take();
        self.publish_kept(held, kept);
    }

    /// Checks and publishes a frame that was kept (`kept`, described by `held`) like one that just arrived, unless it is
    /// stale. When the ring has no slot for it, it is kept again for the wake of fence B.
    fn publish_kept(&mut self, held: Held, kept: Option<RetainedFrame>) {
        let (ring, epoch, live) = {
            let t = lock(&self.shared.target);
            (t.ring.clone(), t.epoch, t.live)
        };
        let region = *lock(&self.shared.region);
        // A pause (new epoch), a resume (restart), a region change or a parked session make the kept frame stale.
        let restart = self.shared.restart.load(Ordering::Acquire);
        let Some(ring) = ring.filter(|_| held_is_current(&held, epoch, live, region, restart))
        else {
            return;
        };
        let Some(kept) = kept.filter(|k| k.size == held.size) else {
            return;
        };
        let view = FrameView::detached(kept.texture.clone(), held.size, held.time);
        self.quiet = None;
        // The owner dropped what it was shown: the kept frame is published whatever it looks like.
        if self.shared.forget.swap(false, Ordering::Acquire) {
            self.last_seen = None;
        }
        let d3d = self.d3d.clone();
        let first = self.published == 0;
        if let Some(until) = self.check_and_publish(&d3d, &view, &ring, epoch, region, first) {
            self.keep_blocked(Some(kept), held, &ring, until);
        }
        // A check that said "same pixels" was made now on the newest frame the capture delivered: the next quiet spell
        // starts now, not at the time stamp of the kept frame.
        if self.quiet.is_some() {
            self.quiet = Some((qpc_100ns(), region));
        }
    }

    /// Whether the tap wants the pixels of this frame.
    fn tapping(&self) -> bool {
        self.tap.as_ref().is_some_and(|t| t.wants_pixels())
    }

    /// One frame through the shared GPU ring. No pixel leaves the GPU: the per-frame work is the
    /// D3D11 copies of [`plan_copies`], one fence signal and the wake-up. A tap reads the slot back
    /// afterwards, once the frame is published.
    ///
    /// `Some(until)` when the ring had no slot: the frame is dropped, to be written again once fence B has reached `until`.
    fn on_frame_gpu(
        &mut self,
        d3d: &D3d,
        frame: &FrameView,
        ring: &Arc<SharedRing>,
        epoch: u64,
        region: Region,
    ) -> Option<u64> {
        if !matches!(&self.plan, Some((r, _)) if *r == region) {
            let ops = valid_rect(region, &self.monitor)
                .map_or_else(Vec::new, |v| plan_copies(region.w, region.h, v));
            self.plan = Some((region, ops));
        }
        let ops = self.plan.as_ref().map_or(&[][..], |(_, o)| o.as_slice());
        let slot = match ring.write(&frame.texture, ops, frame.time, region, epoch) {
            Written::Slot { slot, .. } => slot,
            Written::NoSlot { until } => return until,
            Written::Lost => return None,
        };
        self.published += 1;
        self.counters.published.fetch_add(1, Ordering::Relaxed);
        self.wake.call();
        if self.tapping() {
            self.tap_gpu_slot(d3d, frame, ring, slot, region);
        }
        None
    }

    /// Reads the slot a frame was just copied into and hands it to the tap.
    fn tap_gpu_slot(
        &mut self,
        d3d: &D3d,
        frame: &FrameView,
        ring: &SharedRing,
        slot: usize,
        region: Region,
    ) {
        let spare = std::mem::take(&mut *lock(&self.shared.spare));
        let rect = LocalRect {
            x: 0,
            y: 0,
            w: region.w,
            h: region.h,
        };
        let slot_texture = ring.slot_texture(slot);
        let Some(bgra) = self.reader.read(d3d, slot_texture, frame.size, rect, spare) else {
            return;
        };
        self.show_tap(frame.time, region, true, &bgra);
        *lock(&self.shared.spare) = bgra;
    }

    /// Hands pixels to the tap.
    fn show_tap(&self, time: i64, region: Region, gpu: bool, bgra: &[u8]) {
        if let Some(tap) = &self.tap {
            tap.frame(&TapFrame {
                time,
                region,
                valid: valid_rect(region, &self.monitor),
                gpu,
                bgra,
            });
        }
    }

    /// One frame through CPU memory.
    fn on_frame_cpu(&mut self, d3d: &D3d, frame: &FrameView, region: Region) {
        let spare = std::mem::take(&mut *lock(&self.shared.spare));
        let rect = LocalRect {
            x: 0,
            y: 0,
            w: region.w,
            h: region.h,
        };
        let Some(mut bgra) = self
            .reader
            .read(d3d, &frame.texture, frame.size, rect, spare)
        else {
            return;
        };
        if self.tapping() {
            self.show_tap(frame.time, region, false, &bgra);
        }
        if let Some(v) = valid_rect(region, &self.monitor) {
            fill_off_monitor(&mut bgra, region.w, region.h, v);
        }
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        self.published += 1;
        self.counters.published.fetch_add(1, Ordering::Relaxed);
        let seq = self.shared.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let published = BackdropFrame::new(region, bgra, frame.time, seq);
        if let Some(old) = lock(&self.shared.slot).replace(published) {
            if let Some(bgra) = old.into_bgra() {
                *lock(&self.shared.spare) = bgra;
            }
        }
        self.wake.call();
    }
}
