//! [`WindowFeed`]: a `CreateForWindow` capture session turned into a stream of [`BackdropFrame`]s,
//! the capture half of the thumbnail mirror.
//!
//! One session, region-sized, no cursor, no border, dirty regions reported, `MinUpdateInterval`
//! as the owner asks (1 ms by default; LB2 found that a cap equal to the refresh period drops about
//! one frame in five: a frame that arrives a little early is skipped). The pool thread handles each
//! frame:
//!
//! * a frame that reports no dirty rectangle is not read (counted as `clean`), except the first;
//! * **GPU path**: a frame that reports dirty rectangles but looks like the one published last (the
//!   [`ChangeGate`] reduces it on the GPU and compares) is dropped the same way (`clean` and `unchanged`); after such a
//!   check, frames are dropped unchecked (`clean` and `recheck_skipped`) until `MirrorOptions::pixel_recheck` (100 ms)
//!   of frame time has passed, and the first frame after that is checked again; a check that says "changed" publishes
//!   at once and every frame is checked until the next "same pixels". A start, a resume, a region change, a dropped
//!   frame (`forget_published`) and a tap's wish for pixels all end the quiet spell;
//! * **CPU path**: the pixels are read back, the monitor's edge is repeated over the part of the
//!   region that sticks out of the monitor, alpha is forced to 255 and the frame is parked in a
//!   one-slot mailbox;
//! * **GPU path**: the frame is copied into a slot of the shared ring
//!   ([`SharedRing`]) by the copy plan, a fence is signalled and the UI thread takes the slot.
//!
//! Either way a newer frame replaces an unread one, so `take` always returns the newest.
//!
//! A [`FrameTap`] (tests only) sees every OS frame: while it wants pixels the clean frames are read
//! too, and on the GPU path each published slot is read back for it.

use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};

use windows::{
    core::IInspectable,
    Foundation::TypedEventHandler,
    Graphics::Capture::GraphicsCaptureItem,
};

use super::{
    capture::{
        item_for_window, lock, CaptureSession, D3d, FrameView, LocalRect, Reader, SessionOptions,
    },
    device_pool::{self, AdapterKey},
    error::{win32, Result},
    anim::probe::LandingProbe,
    frame::BackdropFrame,
    gate::{gate_drops, gateable, remember, skips_probe, ChangeGate, Event, Seen},
    geometry::{valid_rect, Region},
    share::{fill_off_monitor, plan_copies, CopyOp, GpuHandles, RingStats, SharedRing},
    source::{SourceCounters, Wake},
    tap::{FrameTap, TapFrame},
};
use crate::monitor::MonitorInfo;

/// Frames in the capture pool.
const POOL_BUFFERS: i32 = 3;

/// How long the steps of a start took, in milliseconds, in order (for the log: where a start spends its time).
#[derive(Clone, Debug, Default)]
pub struct Steps(pub Vec<(&'static str, f64)>);

impl Steps {
    /// Runs `f` and records how long it took under `name`.
    pub fn time<T>(&mut self, name: &'static str, f: impl FnOnce() -> T) -> T {
        let started = std::time::Instant::now();
        let out = f();
        self.0.push((name, started.elapsed().as_secs_f64() * 1000.0));
        out
    }

    /// `name 1.2 ms, other 3.4 ms`.
    pub fn describe(&self) -> String {
        self.0.iter().map(|(n, ms)| format!("{n} {ms:.1} ms")).collect::<Vec<_>>().join(", ")
    }
}

/// What a capture session of one mirror leaves for the next one: the capture device (per adapter) and the shared ring
/// (per region size). Making them is most of what a start costs, and a suspension or a move that keeps the size needs
/// neither again.
///
/// Never shared between mirrors that run together: two rings on one D3D11 immediate context would order each other's
/// `Wait` / `Signal` on one GPU queue, and the glass queue waits for both (a cycle is possible). A mirror that ends
/// parks its device for the next one ([`device_pool`]: the driver leaks a pair of handles for every device it has seen
/// make a shared texture, so a device per mirror leaked at every switch of the glass mode).
#[derive(Default)]
pub struct FeedKeep {
    d3d: Option<(AdapterKey, D3d)>,
    ring: Option<Arc<SharedRing>>,
}

// SAFETY: the device is created multithread protected and its context is only used under that lock; the ring is
// already shared with the capture pool's threads. A mirror hands this from the worker that made it to the UI thread
// and back, never using it on two threads at once.
unsafe impl Send for FeedKeep {}

impl FeedKeep {
    /// Holds neither a device nor a ring.
    pub fn is_empty(&self) -> bool {
        self.d3d.is_none() && self.ring.is_none()
    }

    /// Drops the ring, then parks the device for the next mirror instead of releasing it.
    fn release_device(&mut self) {
        self.ring = None;
        if let Some((key, d3d)) = self.d3d.take() {
            device_pool::park(key, d3d);
        }
    }
}

impl Drop for FeedKeep {
    fn drop(&mut self) {
        self.release_device();
    }
}

/// What [`WindowFeed::start`] needs.
pub struct FeedParams {
    /// The window to capture (`HWND` as an integer).
    pub hwnd: isize,
    /// What the window covers now: the size of the session's ring.
    pub region: Region,
    /// The region the frames are tagged with: the tracker's `laid_out`, which moves with the layout.
    pub tag: Arc<Mutex<Region>>,
    /// The monitor the glass is on.
    pub monitor: MonitorInfo,
    /// Wakes the owner at every published frame and at the closing of the item.
    pub wake: Wake,
    /// The glass's device for the GPU path, `None` for the CPU path.
    pub gpu: Option<GpuHandles>,
    /// A look at every frame (tests).
    pub tap: Option<Arc<dyn FrameTap>>,
    /// `MinUpdateInterval` of the session in 100 ns units.
    pub interval_100ns: i64,
    /// Drop frames whose pixels equal the last published ones ([`ChangeGate`]); GPU path only.
    pub pixel_gate: bool,
    /// How long after a "same pixels" check the frames are dropped unchecked, in 100 ns units
    /// (`MirrorOptions::pixel_recheck`); 0 checks every frame.
    pub recheck_100ns: i64,
    /// The tracker's landing probe: told the time of every frame (`LandingProbe::on_frame`).
    pub probe: Option<Arc<LandingProbe>>,
}

/// Whether the pool thread handles frames, and the ring it writes. Changed while the session lives: a parked session
/// handles nothing.
struct Target {
    /// The GPU path's ring; `None` on the CPU path.
    ring: Option<Arc<SharedRing>>,
    /// The epoch of `ring` the handler writes for ([`SharedRing::discard_pending`]): a frame whose handler started
    /// before a pause is refused by the ring.
    epoch: u64,
    /// Frames are handled. False while the session is parked (nothing is behind the mirror; a frame that was already
    /// on its way is ignored).
    live: bool,
}

/// What the pool thread and the UI thread share.
struct Shared {
    region: Arc<Mutex<Region>>,
    target: Mutex<Target>,
    slot: Mutex<Option<BackdropFrame>>,
    spare: Mutex<Vec<u8>>,
    seq: AtomicU64,
    /// The owner dropped a published frame: the handler forgets what it published last
    /// ([`WindowFeed::forget_published`]).
    forget: AtomicBool,
    /// The session goes live again after a pause: the handler counts its frames from the first again (the first
    /// frame is handled whatever it reports as dirty).
    restart: AtomicBool,
}

/// Whether a frame can be used for a region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fit {
    /// The buffer and the window's content have the size of the region.
    Fits,
    /// The window's content is not the region's size (the window has not taken its size yet, or is parked at one pixel):
    /// the frame shows nothing of the region.
    WrongContent,
    /// Only the pool's buffer is of another size: the GPU ring cannot take it; the CPU path reads what it can.
    WrongBuffer,
}

fn frame_fit(buffer: (u32, u32), content: (u32, u32), region: Region) -> Fit {
    let want = (region.w, region.h);
    if content != want {
        Fit::WrongContent
    } else if buffer != want {
        Fit::WrongBuffer
    } else {
        Fit::Fits
    }
}

/// Owns the pool-thread side: everything the per-frame closure touches.
struct Handler {
    shared: Arc<Shared>,
    counters: Arc<SourceCounters>,
    wake: Wake,
    monitor: MonitorInfo,
    reader: Reader,
    published: u64,
    /// The copy plan of the GPU path for the region it was made for.
    plan: Option<(Region, Vec<CopyOp>)>,
    tap: Option<Arc<dyn FrameTap>>,
    /// The pixel gate is on.
    pixel_gate: bool,
    /// Made when the first frame of a size arrives; `None` before and when the device refused it.
    gate: Option<ChangeGate>,
    /// The frame size the device refused a gate for (not asked again).
    gate_refused: Option<(u32, u32)>,
    /// What the frame last published looked like and for which region.
    last_seen: Option<Seen>,
    /// When (frame timestamp) and for which region the last check said "same pixels", while no frame was published
    /// since: frames inside `recheck_100ns` of it are dropped unchecked ([`skips_probe`]).
    quiet: Option<(i64, Region)>,
    /// `MirrorOptions::pixel_recheck` in 100 ns units.
    recheck_100ns: i64,
    /// The tracker's landing probe, fed the time of every frame.
    probe: Option<Arc<LandingProbe>>,
    /// Set when the feed stops: ends the gate's wait for the GPU and the handling of frames still to come.
    stop: Arc<Event>,
}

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
        self.gate.as_ref()?.probe(d3d, &frame.texture, region, valid, &self.stop)
    }

    fn on_frame(&mut self, d3d: &D3d, frame: &FrameView) {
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
                if skips_probe(self.quiet, frame.time, region, first, self.tapping(), self.recheck_100ns) {
                    self.counters.clean.fetch_add(1, Ordering::Relaxed);
                    self.counters.recheck_skipped.fetch_add(1, Ordering::Relaxed);
                    return;
                }
                let seen = self.probe(d3d, frame, region);
                if gate_drops(seen.as_ref(), self.last_seen.as_ref(), first, self.tapping()) {
                    self.counters.clean.fetch_add(1, Ordering::Relaxed);
                    self.counters.unchanged.fetch_add(1, Ordering::Relaxed);
                    self.quiet = Some((frame.time, region));
                    return;
                }
                // Changed, not reduced, or the first frame: every frame is checked until the next "same pixels".
                self.quiet = None;
                let before = self.published;
                self.on_frame_gpu(d3d, frame, &ring, epoch, region);
                // Only a frame that was published is what the glass shows.
                self.last_seen = remember(self.published != before, seen, self.last_seen.take());
            }
            // The ring's textures have the size of the region: a frame of another size cannot be
            // copied into them.
            Some(_) => {}
            None => self.on_frame_cpu(d3d, frame, region),
        }
    }

    /// Whether the tap wants the pixels of this frame.
    fn tapping(&self) -> bool {
        self.tap.as_ref().is_some_and(|t| t.wants_pixels())
    }

    /// One frame through the shared GPU ring. No pixel leaves the GPU: the per-frame work is the
    /// D3D11 copies of [`plan_copies`], one fence signal and the wake-up. A tap reads the slot back
    /// afterwards, once the frame is published.
    fn on_frame_gpu(&mut self, d3d: &D3d, frame: &FrameView, ring: &Arc<SharedRing>, epoch: u64, region: Region) {
        if !matches!(&self.plan, Some((r, _)) if *r == region) {
            let ops = valid_rect(region, &self.monitor)
                .map_or_else(Vec::new, |v| plan_copies(region.w, region.h, v));
            self.plan = Some((region, ops));
        }
        let ops = self.plan.as_ref().map_or(&[][..], |(_, o)| o.as_slice());
        let Some((_, slot)) = ring.write(&frame.texture, ops, frame.time, region, epoch) else {
            return;
        };
        self.published += 1;
        self.counters.published.fetch_add(1, Ordering::Relaxed);
        self.wake.call();
        if self.tapping() {
            self.tap_gpu_slot(d3d, frame, ring, slot, region);
        }
    }

    /// Reads the slot a frame was just copied into and hands it to the tap.
    fn tap_gpu_slot(&mut self, d3d: &D3d, frame: &FrameView, ring: &SharedRing, slot: usize, region: Region) {
        let spare = std::mem::take(&mut *lock(&self.shared.spare));
        let rect = LocalRect { x: 0, y: 0, w: region.w, h: region.h };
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
            tap.frame(&TapFrame { time, region, valid: valid_rect(region, &self.monitor), gpu, bgra });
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

/// The capture session of one window and its mailbox.
///
/// A session lives as long as the region keeps its size: every `CreateCaptureSession` + `StartCapture` leaves about
/// 0.56 MB of GPU memory behind that nothing gives back (and so does a `Recreate` of the pool for another size, which
/// is why a new size gets a new session). A fullscreen app [`pause`](Self::pause)s it and the end of the app
/// [`resume`](Self::resume)s it; the thumbnails are gone meanwhile, so the window is empty and no frame comes.
pub struct WindowFeed {
    shared: Arc<Shared>,
    session: Option<CaptureSession>,
    ring: Option<Arc<SharedRing>>,
    /// The capture device and the ring: released (parked) with the feed, or handed to the next session by
    /// [`finish`](Self::finish).
    keep: FeedKeep,
    /// The size of the region the session was made for.
    size: (u32, u32),
    /// The item and the token of its `Closed` handler (`SourceCounters::closed`).
    closed_hook: Option<(GraphicsCaptureItem, i64)>,
    /// Set before the session is dropped: the handler that is running leaves its wait for the GPU, so dropping the
    /// session (which waits for that handler) does not wait for the GPU.
    stop: Arc<Event>,
}

impl WindowFeed {
    /// Starts a session on the mirror window of `params`. With a `gpu`, frames stay on the GPU
    /// ([`SharedRing`]); without it they are read back. The capture device and the ring of `keep` are used again when
    /// they fit (same adapter, same size) and made otherwise; `keep` holds what this session uses afterwards. Each
    /// step is timed into `steps`.
    pub fn start(
        params: FeedParams,
        counters: Arc<SourceCounters>,
        keep: &mut FeedKeep,
        steps: &mut Steps,
    ) -> Result<Self> {
        let FeedParams { hwnd, region, tag, monitor, wake, gpu, tap, interval_100ns, pixel_gate, recheck_100ns, probe } =
            params;
        let shared = Arc::new(Shared {
            region: tag,
            target: Mutex::new(Target { ring: None, epoch: 0, live: true }),
            slot: Mutex::new(None),
            spare: Mutex::new(Vec::new()),
            seq: AtomicU64::new(0),
            forget: AtomicBool::new(false),
            restart: AtomicBool::new(false),
        });
        let stop = Arc::new(Event::new(true).map_err(win32("CreateEventW"))?);
        // The GPU path: the capture device must be on the glass's adapter, and the shared ring is
        // made on it before the session starts.
        let size = (region.w, region.h);
        let mut epoch = 0;
        let (d3d, ring) = match &gpu {
            Some(handles) => {
                let luid = handles.adapter_luid()?;
                let key = (luid.LowPart, luid.HighPart);
                let d3d = match keep.d3d.as_ref().filter(|(k, _)| *k == key) {
                    Some((_, d3d)) => d3d.clone(),
                    None => {
                        // A ring belongs to its device; a device of another adapter is parked.
                        keep.release_device();
                        let d3d = match device_pool::take(key) {
                            Some(d3d) => d3d,
                            None => steps.time("capture device", || D3d::on_adapter(luid))?,
                        };
                        keep.d3d = Some((key, d3d.clone()));
                        d3d
                    }
                };
                let ring = match keep.ring.as_ref().filter(|r| r.size() == size) {
                    Some(ring) => {
                        epoch = ring.discard_pending();
                        ring.clone()
                    }
                    None => {
                        keep.ring = None;
                        let ring = steps.time("shared ring", || SharedRing::new(handles, &d3d, size))?;
                        epoch = ring.epoch();
                        keep.ring = Some(ring.clone());
                        ring
                    }
                };
                (d3d, Some(ring))
            }
            None => (steps.time("capture device", D3d::new)?, None),
        };
        counters.reset_closed();
        *lock(&shared.target) = Target { ring: ring.clone(), epoch, live: true };
        let (closed_counters, closed_wake) = (counters.clone(), wake.clone());
        let mut handler = Handler {
            shared: shared.clone(),
            counters,
            wake,
            monitor,
            reader: Reader::default(),
            published: 0,
            plan: None,
            tap,
            pixel_gate,
            gate: None,
            gate_refused: None,
            last_seen: None,
            quiet: None,
            recheck_100ns,
            probe,
            stop: stop.clone(),
        };
        let item = steps.time("capture item", || item_for_window(hwnd))?;
        // The item closes when the secure desktop takes over (Win+L, a UAC prompt) or the window is gone: the session
        // then delivers nothing more, and the owner needs to hear of it (it cannot tell that from an idle desktop).
        let closed_hook = item
            .Closed(&TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                closed_counters.closed.store(true, Ordering::Release);
                closed_wake.call();
                Ok(())
            }))
            .ok()
            .map(|token| (item.clone(), token));
        let session = steps.time("capture session", || {
            CaptureSession::start(
                d3d,
                item,
                SessionOptions {
                    min_update_100ns: Some(interval_100ns),
                    buffers: POOL_BUFFERS,
                    every_frame: false,
                    dirty_report: true,
                },
                move |d3d, frame| handler.on_frame(d3d, frame),
            )
        })?;
        Ok(Self {
            shared,
            session: Some(session),
            ring,
            // The device and the ring belong to the feed from here on: they are parked with it.
            keep: std::mem::take(keep),
            size,
            closed_hook,
            stop,
        })
    }

    /// The size of the region the session was made for: its pool's buffers, the ring's slots and the frames it
    /// delivers have this size.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The session handles frames (false while parked).
    pub fn is_live(&self) -> bool {
        lock(&self.shared.target).live
    }

    /// Stops handling frames and drops the unread one (the thumbnails behind the mirror are going away): the session
    /// and the device stay. A frame whose handler already started is refused by the ring (a new epoch). Never blocks.
    pub fn pause(&mut self) {
        lock(&self.shared.target).live = false;
        match &self.ring {
            Some(ring) => {
                let epoch = ring.discard_pending();
                lock(&self.shared.target).epoch = epoch;
            }
            None => *lock(&self.shared.slot) = None,
        }
    }

    /// Handles frames again, counting from the first (a frame is handled whatever it reports as dirty and whatever the
    /// last published one looked like). Call it just before the mirror window takes the size the session was made
    /// for: that change of size is what makes the next frame (a frame pool delivers nothing while its window does not
    /// change, also not at a `Recreate`). Never blocks.
    pub fn resume(&mut self) {
        self.shared.restart.store(true, Ordering::Release);
        if self.ring.is_none() {
            // The CPU path: a frame the handler parked after `pause` looked at the target must not be shown.
            *lock(&self.shared.slot) = None;
        }
        lock(&self.shared.target).live = true;
    }

    /// Ends the session and hands back the capture device and the ring, for the next session of the mirror (a new
    /// size needs a new session: the ring's slots and the pool's buffers have the size of the region).
    pub fn finish(mut self) -> FeedKeep {
        self.stop();
        std::mem::take(&mut self.keep)
    }
    /// The owner dropped a frame it took (stale region, failed upload): the next frame is published whatever it
    /// looks like. Never blocks.
    pub fn forget_published(&self) {
        self.shared.forget.store(true, Ordering::Release);
    }

    /// A frame waits for [`take`](Self::take). Never blocks.
    pub fn has_frame(&self) -> bool {
        match &self.ring {
            Some(ring) => ring.has_pending(),
            None => lock(&self.shared.slot).is_some(),
        }
    }

    /// The newest frame not yet taken.
    pub fn take(&mut self) -> Option<BackdropFrame> {
        if let Some(ring) = &self.ring {
            let frame = ring.take()?;
            let (time, region) = (frame.time, frame.region);
            return Some(BackdropFrame::gpu(region, frame, time));
        }
        lock(&self.shared.slot).take()
    }

    /// Gives a CPU buffer back for the next frame.
    pub fn recycle(&mut self, bgra: Vec<u8>) {
        *lock(&self.shared.spare) = bgra;
    }

    /// What the GPU ring counted; `None` on the CPU path.
    pub fn ring_stats(&self) -> Option<RingStats> {
        self.ring.as_ref().map(|r| r.stats())
    }

    /// Stops the session (no handler call starts after this returns); the frame already parked
    /// stays available.
    pub fn stop(&mut self) {
        self.stop.set();
        self.session = None;
        if let Some((item, token)) = self.closed_hook.take() {
            let _ = item.RemoveClosed(token);
        }
    }
}

impl Drop for WindowFeed {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::dwm_flush;

    #[test]
    fn a_frame_of_a_window_that_has_not_taken_its_size_is_not_a_frame_of_the_region() {
        let region = Region { x: 0, y: 0, w: 300, h: 60 };
        let size = (300, 60);
        assert_eq!(frame_fit(size, size, region), Fit::Fits);
        // The pool's buffers have the region's size while the window is still one pixel: the content tells.
        assert_eq!(frame_fit(size, (1, 1), region), Fit::WrongContent);
        assert_eq!(frame_fit(size, (300, 1), region), Fit::WrongContent);
        // A buffer of another size with the right content (an old pool): only the GPU ring refuses it.
        assert_eq!(frame_fit((301, 60), size, region), Fit::WrongBuffer);
        // Both wrong: the content decides.
        assert_eq!(frame_fit((1, 1), (1, 1), region), Fit::WrongContent);
    }

    /// A measurement, not a check (`cargo test -p dbb-win -- --ignored --nocapture start_steps`): what the parts of a
    /// capture start cost that need no window, and what a [`FeedKeep`] saves on the next start of the same size.
    #[test]
    #[ignore = "measurement; needs a DX12 adapter and the desktop compositor"]
    fn start_steps_without_a_window() {
        let Ok(gpu) = dbb_glass::Gpu::new(wgpu::Backends::DX12) else {
            eprintln!("no DX12 adapter: skipped");
            return;
        };
        let handles = GpuHandles { device: gpu.device.clone() };
        let mut steps = Steps::default();
        let luid = handles.adapter_luid().expect("luid");
        let d3d = steps.time("capture device", || D3d::on_adapter(luid)).expect("device");
        let first = steps.time("shared ring (first)", || SharedRing::new(&handles, &d3d, (1920, 100))).expect("ring");
        let second = steps.time("shared ring (second)", || SharedRing::new(&handles, &d3d, (1920, 100))).expect("ring");
        assert_eq!(first.size(), second.size());
        steps.time("dwm flush", dwm_flush);
        steps.time("dwm flush", dwm_flush);
        eprintln!("start steps: {}", steps.describe());
    }
}
