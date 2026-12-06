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
mod tests {
    use super::*;

    const MS: i64 = 10_000;

    #[test]
    fn a_disarmed_probe_ignores_frames() {
        let p = LandingProbe::default();
        p.on_frame(100 * MS, 0);
        p.on_frame(101 * MS, 3);
        assert_eq!(p.take(), None);
        assert!(!p.is_armed());
    }

    #[test]
    fn a_frame_older_than_the_post_is_ignored() {
        let p = LandingProbe::default();
        p.arm(100 * MS, 104 * MS);
        p.on_frame(103 * MS, 0);
        assert!(p.is_armed());
        assert_eq!(p.take(), None);
        // Even with skipped frames before it: they are older still.
        p.on_frame(102 * MS, 2);
        assert!(p.is_armed());
    }

    #[test]
    fn the_first_frame_after_the_post_is_the_landing_and_disarms() {
        let p = LandingProbe::default();
        p.arm(100 * MS, 104 * MS);
        p.on_frame(104 * MS, 0);
        assert!(!p.is_armed());
        // A later frame does not change the sample.
        p.on_frame(109 * MS, 0);
        assert_eq!(p.take(), Some(4 * MS));
        assert_eq!(p.take(), None, "a sample is taken once");
    }

    #[test]
    fn skipped_frames_before_the_landing_disarm_without_a_sample() {
        let p = LandingProbe::default();
        p.arm(100 * MS, 104 * MS);
        p.on_frame(110 * MS, 1);
        assert!(!p.is_armed());
        assert_eq!(p.take(), None);
        // Nothing follows until the next arm.
        p.on_frame(115 * MS, 0);
        assert_eq!(p.take(), None);
    }

    #[test]
    fn a_new_arm_replaces_an_unused_one() {
        let p = LandingProbe::default();
        p.arm(100 * MS, 104 * MS);
        p.arm(120 * MS, 124 * MS);
        p.on_frame(125 * MS, 0);
        assert_eq!(p.take(), Some(5 * MS), "counted from the second tick");
    }

    #[test]
    fn a_new_arm_forgets_the_sample_of_the_old_one() {
        let p = LandingProbe::default();
        p.arm(100 * MS, 104 * MS);
        p.on_frame(105 * MS, 0);
        // The sample waits to be taken; the tracker arms again first (a tick that took none).
        p.arm(120 * MS, 124 * MS);
        assert!(p.is_armed());
        assert_eq!(p.take(), None, "the old landing is not the new arm's");
        p.on_frame(127 * MS, 0);
        assert_eq!(p.take(), Some(7 * MS));
    }

    #[test]
    fn clear_forgets_the_arm_and_the_sample() {
        let p = LandingProbe::default();
        p.arm(100 * MS, 104 * MS);
        p.on_frame(105 * MS, 0);
        p.arm(120 * MS, 124 * MS);
        p.clear();
        assert!(!p.is_armed());
        assert_eq!(p.take(), None);
    }

    #[test]
    fn the_trace_is_off_until_asked_for_and_drains_once() {
        let p = LandingProbe::default();
        assert!(!p.tracing());
        p.set_trace(true);
        p.record(LandingRecord {
            tick_at: 1,
            posted_at: 2,
            landing: Some(3),
        });
        assert_eq!(p.drain_trace().len(), 1);
        assert!(p.drain_trace().is_empty());
        p.set_trace(false);
        assert!(!p.tracing());
    }
}
