//! The frame-rate limit of one window (`motion.fps_ratio`, docs/visual-design.md 4). Pure: no clock, no window.
//!
//! The frame clock ticks once per compositor frame (279 times a second on a 279 Hz display). A window that is limited to
//! `ratio × refresh rate` frames per second draws on some of the ticks only. The rule keeps a plan: the time the next
//! frame is due, moved on by one interval per drawn frame (not set to "now + interval"), so a ratio that is not a whole
//! divisor of the tick rate still averages out, and 0.5 gives exactly every second tick. A tick may be a little early
//! ([`EARLY`] of a tick period) and still count, so jitter of the tick times does not move a frame to the next tick.
//!
//! Animations are time-based and keep advancing on every tick (the caller advances them, then asks this rule whether to
//! draw), so their duration and curves do not change, only the number of frames drawn. The frame that ends a run is
//! always drawn: the clock parks with it, so a frame skipped there would never come.

/// 100 ns units per second (the frame clock's time base).
const UNITS_PER_SECOND: f64 = 10_000_000.0;

/// How much earlier than its due time a tick may arrive and still draw, as a divisor of the tick period (a third).
const EARLY: i64 = 3;

/// The frame skip of one window or monitor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameLimit {
    /// The time between two drawn frames (100 ns); 0 is no limit.
    interval: i64,
    /// When the next frame is due (QPC, 100 ns).
    next: i64,
}

impl FrameLimit {
    /// The limit in frames per second; `None` (or a number that is not positive and finite) is no limit. The plan of the
    /// next frame is kept, so a change of the rate while an animation runs needs no restart.
    pub fn set_fps(&mut self, fps: Option<f64>) {
        self.interval = match fps {
            Some(f) if f.is_finite() && f > 0.0 => (UNITS_PER_SECOND / f).round() as i64,
            _ => 0,
        };
    }

    /// No limit: [`FrameLimit::should_draw`] is always `true`.
    #[cfg(test)]
    pub fn is_off(&self) -> bool {
        self.interval == 0
    }

    /// Whether the tick at `now` (QPC, 100 ns; `period`: the measured tick period, 100 ns) draws. `running`: the
    /// animation goes on after this tick; the tick that ends it (`false`) always draws, and the plan starts over from it.
    pub fn should_draw(&mut self, now: i64, period: i64, running: bool) -> bool {
        if self.interval == 0 {
            return true;
        }
        let early = period.clamp(0, self.interval) / EARLY;
        if running && now + early < self.next {
            return false;
        }
        // On the plan: the next frame is one interval after this one's due time. A frame that is a whole interval late
        // (a run that starts after a rest, a stall) starts the plan over from now.
        self.next = if running && now - self.next < self.interval {
            self.next + self.interval
        } else {
            now + self.interval
        };
        true
    }
}

#[cfg(test)]
mod tests;
