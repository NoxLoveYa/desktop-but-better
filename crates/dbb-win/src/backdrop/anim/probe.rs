//! The landing probe: how long after a compositor tick an update of the thumbnails shows up in the
//! mirror's own capture.
//!
//! The tracker [`arm`](LandingProbe::arm)s it after the `DwmUpdateThumbnailProperties` calls of a tick
//! (`tick_at`: the compositor tick the poses were computed for; `posted_at`: when the calls returned,
//! both in [`qpc_100ns`](crate::clock::qpc_100ns) units). The capture handler of the mirror calls
//! [`on_frame`](LandingProbe::on_frame) for every frame; the first frame whose `SystemRelativeTime` is
//! not before `posted_at` is the frame the update landed in, and `landing = frame time - tick_at`. The
//! tracker [`take`](LandingProbe::take)s the sample at its next tick.
//!
//! Three atomics and no lock: a disarmed probe costs one relaxed load per mirror frame, an armed one a
//! few more for one frame, and nothing runs while no animation does (the probe is armed by ticks only).
//! Nothing in this file calls Windows.

use std::sync::{
    atomic::{AtomicBool, AtomicI64, Ordering},
    Mutex,
};

/// `result` when there is no sample.
const NONE: i64 = i64::MIN;

/// One tick of the tracker as the probe saw it (the spike's diagnostic trace).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LandingRecord {
    /// The compositor tick the poses were computed for.
    pub tick_at: i64,
    /// When the tick's `DwmUpdateThumbnailProperties` calls had returned.
    pub posted_at: i64,
    /// `frame time - tick_at` of the frame the update landed in; `None`: no sample came before the
    /// next tick (no mirror frame, or a skipped one).
    pub landing: Option<i64>,
}

/// Shared between the tracker thread (arms, takes) and the capture pool thread (feeds frames).
#[derive(Debug)]
pub struct LandingProbe {
    /// The time the update was posted; 0: disarmed.
    posted_at: AtomicI64,
    tick_at: AtomicI64,
    /// The landing of the last sample in 100 ns, [`NONE`] when there is none.
    result: AtomicI64,
    /// The tracker records every tick into `trace` (the spike's tests; off in the product).
    trace_on: AtomicBool,
    trace: Mutex<Vec<LandingRecord>>,
}

impl Default for LandingProbe {
    fn default() -> Self {
        Self {
            posted_at: AtomicI64::new(0),
            tick_at: AtomicI64::new(0),
            result: AtomicI64::new(NONE),
            trace_on: AtomicBool::new(false),
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl LandingProbe {
    /// Waits for the first mirror frame at or after `posted_at`. Replaces an arm that was not used, and forgets the
    /// sample it left. `posted_at` must be above 0.
    pub fn arm(&self, tick_at: i64, posted_at: i64) {
        // Disarmed first: the capture thread that is in `on_frame` with the old arm loses its disarming race and
        // cannot pair the old `posted_at` with the new `tick_at`, and a sample it stores later for the old tick is
        // caught by its own `tick_at` check.
        self.posted_at.store(0, Ordering::Release);
        // A sample of the previous arm that nobody took is not the landing of this one.
        self.result.store(NONE, Ordering::Relaxed);
        self.tick_at.store(tick_at, Ordering::Relaxed);
        // Release: the capture thread that sees `posted_at` sees `tick_at` (and the cleared result) too.
        self.posted_at.store(posted_at.max(1), Ordering::Release);
    }

    /// Stops waiting and forgets an unused sample (the animation burst is over).
    pub fn clear(&self) {
        self.posted_at.store(0, Ordering::Release);
        self.result.store(NONE, Ordering::Relaxed);
    }

    /// One mirror frame: `time` is its `SystemRelativeTime`, `skipped_before` the frames the capture
    /// closed unread before it. Disarmed: one load and out.
    pub fn on_frame(&self, time: i64, skipped_before: u32) {
        let posted = self.posted_at.load(Ordering::Acquire);
        if posted == 0 {
            return;
        }
        // A late delivery of a frame composed before the update was posted: not the landing frame.
        if time < posted {
            return;
        }
        // The landing frame may be one the capture closed unread: no sample.
        if skipped_before > 0 {
            let _ = self
                .posted_at
                .compare_exchange(posted, 0, Ordering::AcqRel, Ordering::Relaxed);
            return;
        }
        let tick = self.tick_at.load(Ordering::Relaxed);
        // Only the thread that disarms stores the sample, and not when the tracker armed again meanwhile
        // (`tick` may then belong to the new arm).
        if self
            .posted_at
            .compare_exchange(posted, 0, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
            && self.tick_at.load(Ordering::Relaxed) == tick
        {
            self.result.store(time - tick, Ordering::Release);
        }
    }

    /// The landing of the last sample in 100 ns, once.
    pub fn take(&self) -> Option<i64> {
        match self.result.swap(NONE, Ordering::AcqRel) {
            NONE => None,
            landing => Some(landing),
        }
    }

    /// Whether an arm waits for its frame.
    pub fn is_armed(&self) -> bool {
        self.posted_at.load(Ordering::Acquire) != 0
    }

    /// Starts or stops the trace of [`LandingRecord`]s (clears it).
    pub fn set_trace(&self, on: bool) {
        self.trace.lock().unwrap_or_else(|p| p.into_inner()).clear();
        self.trace_on.store(on, Ordering::Relaxed);
    }

    /// Whether the tracker records its ticks.
    pub fn tracing(&self) -> bool {
        self.trace_on.load(Ordering::Relaxed)
    }

    /// Adds a record (the tracker; only while [`tracing`](Self::tracing)).
    pub fn record(&self, record: LandingRecord) {
        self.trace
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(record);
    }

    /// The records since the last call.
    pub fn drain_trace(&self) -> Vec<LandingRecord> {
        std::mem::take(&mut *self.trace.lock().unwrap_or_else(|p| p.into_inner()))
    }
}

#[cfg(test)]
mod tests;
