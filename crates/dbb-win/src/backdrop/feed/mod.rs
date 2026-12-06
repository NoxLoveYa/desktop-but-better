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
//!   frame (`forget_published`) and a tap's wish for pixels all end the quiet spell. The newest frame dropped
//!   unchecked is kept (its pool buffer stays pinned, no copy; a newer one replaces it) and a one-shot timer ([`OneShot`], armed only while one is kept) checks it when the
//!   interval ends, unless a newer frame was checked first ([`Recheck`]): the capture sends frames only on change, so
//!   a change inside the interval would otherwise stay off the glass until something else redraws. During the quiet spell
//!   the session's `MinUpdateInterval` is the recheck interval too, so Windows delivers a frame per tick instead of per
//!   change; it goes back to the owner's value when the spell ends (before the kept frame is checked, which releases a
//!   frame Windows holds), after a "changed" check, and at a resume, `forget_published` or region change
//!   ([`Pace`](crate::backdrop::gate::Pace), [`LaidOut`]), so no change is shown later than without it;
//! * **CPU path**: the pixels are read back, the monitor's edge is repeated over the part of the
//!   region that sticks out of the monitor, alpha is forced to 255 and the frame is parked in a
//!   one-slot mailbox;
//! * **GPU path**: the frame is copied into a slot of the shared ring
//!   ([`SharedRing`]) by the copy plan, a fence is signalled and the UI thread takes the slot. A frame for which the
//!   ring has no free slot (the glass holds one, fence B has not reached the reads of the others) is dropped and
//!   counted, but kept ([`Blocked`](handler::Blocked)): fence B wakes the handler ([`PoolWait`]) once a slot can be
//!   written, and the newest kept frame is written then, so the last frame of a change is never lost. A newer frame
//!   replaces it.
//!
//! Either way a newer frame replaces an unread one, so `take` always returns the newest.
//!
//! A [`FrameTap`] (tests only) sees every OS frame: while it wants pixels the clean frames are read
//! too, and on the GPU path each published slot is read back for it.

use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};

use windows::Graphics::Capture::GraphicsCaptureItem;

use super::{
    anim::probe::LandingProbe,
    capture::{lock, CaptureSession, IntervalSwitch},
    device_pool::{self, Lease},
    frame::BackdropFrame,
    gate::{Event, PoolWait},
    geometry::Region,
    share::{GpuHandles, RingStats, SharedRing},
    source::Wake,
    tap::FrameTap,
    timer::OneShot,
};
use crate::monitor::MonitorInfo;

mod handler;
mod laid_out;
mod start;

pub use laid_out::LaidOut;

/// Frames in the capture pool: the one the handler works on, one kept frame of a quiet spell
/// ([`Handler::hold_skipped`]) and two for DWM to write into.
const POOL_BUFFERS: i32 = 4;

/// How long the steps of a start took, in milliseconds, in order (for the log: where a start spends its time).
#[derive(Clone, Debug, Default)]
pub struct Steps(pub Vec<(&'static str, f64)>);

impl Steps {
    /// Runs `f` and records how long it took under `name`.
    pub fn time<T>(&mut self, name: &'static str, f: impl FnOnce() -> T) -> T {
        let started = std::time::Instant::now();
        let out = f();
        self.0
            .push((name, started.elapsed().as_secs_f64() * 1000.0));
        out
    }

    /// `name 1.2 ms, other 3.4 ms`.
    pub fn describe(&self) -> String {
        self.0
            .iter()
            .map(|(n, ms)| format!("{n} {ms:.1} ms"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// What a capture session of one mirror leaves for the next one: the capture device (per adapter) and the shared ring
/// (per region size). Making them is most of what a start costs, and a suspension or a move that keeps the size needs
/// neither again.
///
/// The device is the adapter's one, shared with every mirror that runs ([`device_pool`]): the ring never waits on the
/// GPU, so two rings on one immediate context cannot order each other. A mirror that ends lets go of it; the last one
/// parks it for the next (the driver leaks a pair of handles for every device it has seen make a shared texture, so a
/// device per mirror leaked at every switch of the glass mode).
#[derive(Default)]
pub struct FeedKeep {
    d3d: Option<Lease>,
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
        if let Some(lease) = self.d3d.take() {
            device_pool::park(lease);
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
    /// The region the frames are tagged with: the tracker's `laid_out`, which moves with the layout. The tracker's
    /// writes ([`LaidOut::set`]) release the session's slow interval.
    pub tag: Arc<LaidOut>,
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
    /// Set when the start is not wanted any more (the mirror stopped): a start that waits for another one's capture
    /// device ([`device_pool::take`]) gives up.
    pub cancelled: Arc<AtomicBool>,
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
    region: Arc<LaidOut>,
    /// The session's interval, fast or slow ([`Pace`](crate::backdrop::gate::Pace)); `None` when the interval stays as
    /// the owner asked: no GPU path or no pixel gate (every frame is published or checked), no timer for the end of a
    /// quiet spell, or a recheck interval no longer than the capture interval.
    pace: Option<Arc<IntervalSwitch>>,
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
    /// The timer for the frame kept after a quiet check ([`Handler::hold_skipped`]); cancelled and waited for in
    /// [`stop`](Self::stop), before the handler goes.
    timer: Option<OneShot>,
    /// The wait on fence B for the frame the ring had no slot for ([`Handler::keep_blocked`]); cancelled and waited for
    /// in [`stop`](Self::stop), after the timer.
    slot_wait: Option<PoolWait>,
}

impl WindowFeed {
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
        self.kick();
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
        self.kick();
    }

    /// How many times the capture interval was changed (a measurement); `None` when it never is.
    pub fn interval_sets(&self) -> Option<u64> {
        self.shared.pace.as_ref().map(|p| p.sets())
    }

    /// The next frame must not wait for a slow interval. The UI thread only counts the kick and arms the recheck timer
    /// for "now" (two atomics and a `SetThreadpoolTimer`, no lock, no WinRT call): a pool thread sets the interval
    /// ([`IntervalSwitch::take_wanted`]), as does the next frame. A fire that finds no spell to end does nothing.
    fn kick(&self) {
        let (Some(pace), Some(timer)) = (&self.shared.pace, &self.timer) else {
            return;
        };
        pace.kick_deferred();
        timer.handle().arm(1);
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
        // The setter keeps the session object alive: it goes first.
        if let Some(pace) = &self.shared.pace {
            pace.detach();
        }
        self.session = None;
        // No due time, and a callback that runs (it sees `stop` and leaves) has finished: no handler call starts after
        // this returns, from the timer either.
        self.timer = None;
        self.slot_wait = None;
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
mod tests;
