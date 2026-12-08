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

/// How far the measured tick rate may be from the monitor's reported refresh rate (a fraction of it) and still count as
/// that monitor's own clock. The system reports whole Hz (59.94 as 59, 280 as 279), so the reported rate is a little off.
const SAME_CLOCK: f64 = 0.03;

/// The frame skip of one window or monitor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameLimit {
    /// The limit as a share of the refresh rate; 1 is no limit.
    ratio: f64,
    /// The monitor's reported refresh rate (Hz); 0 is no limit.
    refresh_hz: u32,
    /// When the next frame is due (QPC, 100 ns).
    next: i64,
}

impl FrameLimit {
    /// The limit `ratio` of `refresh_hz` (`motion.fps_ratio` of a monitor); a ratio of 1 or more, a refresh rate of 0 or a
    /// ratio that is not positive and finite is no limit. The plan of the next frame is kept, so a change of the rate while
    /// an animation runs needs no restart.
    pub fn set(&mut self, ratio: f32, refresh_hz: u32) {
        let ratio = f64::from(ratio);
        let limited = ratio.is_finite() && ratio > 0.0 && ratio < 1.0 && refresh_hz > 0;
        (self.ratio, self.refresh_hz) = if limited {
            (ratio, refresh_hz)
        } else {
            (1.0, 0)
        };
    }

    /// No limit: [`FrameLimit::should_draw`] is always `true`.
    #[cfg(test)]
    pub fn is_off(&self) -> bool {
        self.refresh_hz == 0
    }

    /// The time between two drawn frames (100 ns) for a tick period of `period`. A clock that runs at the monitor's rate
    /// (within [`SAME_CLOCK`]) gives `period / ratio`: the plan then follows the real tick times, which the reported whole
    /// Hz cannot (it would drift, and a frame would wait one tick more every second or so). Any other clock (a monitor
    /// slower than the compositor's) gives `ratio × refresh rate` frames a second.
    fn interval(&self, period: i64) -> i64 {
        let hz = f64::from(self.refresh_hz);
        let ticks_per_second = if period > 0 {
            UNITS_PER_SECOND / period as f64
        } else {
            0.0
        };
        if (ticks_per_second - hz).abs() <= SAME_CLOCK * hz {
            (period as f64 / self.ratio).round() as i64
        } else {
            (UNITS_PER_SECOND / (self.ratio * hz)).round() as i64
        }
    }

    /// Whether the tick at `now` (QPC, 100 ns; `period`: the measured tick period, 100 ns) draws. `running`: the
    /// animation goes on after this tick; the tick that ends it (`false`) always draws, and the plan starts over from it.
    pub fn should_draw(&mut self, now: i64, period: i64, running: bool) -> bool {
        if self.refresh_hz == 0 {
            return true;
        }
        let interval = self.interval(period);
        let early = period.clamp(0, interval) / EARLY;
        if running && now + early < self.next {
            return false;
        }
        // On the plan: the next frame is one interval after this one's due time. A frame that is a whole interval late
        // (a run that starts after a rest, a stall) starts the plan over from now.
        self.next = if running && now - self.next < interval {
            self.next + interval
        } else {
            now + interval
        };
        true
    }
}

#[cfg(test)]
mod magnify_tests;
#[cfg(test)]
mod slide_tests;
#[cfg(test)]
mod tests;
