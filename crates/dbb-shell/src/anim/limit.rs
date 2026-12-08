//! The frame-rate limit of one window (`motion.fps_ratio`, docs/visual-design.md 1). Pure: no clock, no window.
//!
//! The frame clock ticks once per compositor frame (279 times a second on a 279 Hz display). A window that is limited to
//! `ratio × refresh rate` frames per second draws on some of the ticks only. The rule paces by counting ticks, not by
//! comparing times: each tick adds the share of a frame it is worth to a credit, and a frame is drawn when the credit
//! reaches 1. On the monitor's own clock a tick is worth `ratio` of a frame, so 0.5 draws exactly every second tick and
//! 0.25 every fourth whatever the jitter of the tick times or the error of the measured period; a ratio that is not a
//! whole divisor (0.75) averages out, 3 frames in 4 ticks. A tick the clock did not deliver is counted from the time
//! since the last one (`round(elapsed / period)`), so it is not lost.
//!
//! Animations are time-based and keep advancing on every tick (the caller advances them, then asks this rule whether to
//! draw), so their duration and curves do not change, only the number of frames drawn. The frame that ends a run is
//! always drawn: the clock parks with it, so a frame skipped there would never come. The first tick after a rest draws
//! at once (an input is never delayed), and a ratio of 1 is one frame per refresh of the monitor, not "no limit": on a
//! clock faster than the monitor (mixed refresh rates) it draws at the monitor's rate.

/// 100 ns units per second (the frame clock's time base).
const UNITS_PER_SECOND: f64 = 10_000_000.0;

/// How far the measured tick rate may be from the monitor's reported refresh rate (a fraction of it) and still count as
/// that monitor's own clock. The system reports whole Hz (59.94 as 59, 280 as 279), so the reported rate is a little off.
const SAME_CLOCK: f64 = 0.03;

/// A credit this close below 1 is a whole frame (the credit is a sum of floats: three quarters of a tick, four times).
const DUE_SLACK: f64 = 1e-6;

/// The frame skip of one window or monitor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameLimit {
    /// The limit as a share of the refresh rate, 0 to 1; 1 is one frame per refresh.
    ratio: f64,
    /// The monitor's reported refresh rate (Hz); 0 is no limit (the monitor is gone or says nothing).
    refresh_hz: u32,
    /// The frames the ticks since the last drawn one are worth; a drawn frame takes 1.
    credit: f64,
    /// The time of the last tick of the run on (QPC, 100 ns); `None` at rest.
    last: Option<i64>,
}

impl FrameLimit {
    /// The limit `ratio` of `refresh_hz` (`motion.fps_ratio` of a monitor, as `dbb_config::effective_ratio` gives it); a
    /// ratio above 1 is 1. No limit only for a refresh rate of 0 or a ratio that is not positive and finite. The credit
    /// is kept, so a change of the rate while an animation runs needs no restart.
    pub fn set(&mut self, ratio: f32, refresh_hz: u32) {
        let ratio = f64::from(ratio);
        let limited = ratio.is_finite() && ratio > 0.0 && refresh_hz > 0;
        (self.ratio, self.refresh_hz) = if limited {
            (ratio.min(1.0), refresh_hz)
        } else {
            (1.0, 0)
        };
    }

    /// No limit: [`FrameLimit::should_draw`] is always `true`.
    #[cfg(test)]
    pub fn is_off(&self) -> bool {
        self.refresh_hz == 0
    }

    /// The frames a tick is worth for a tick period of `period` (100 ns). A clock that runs at the monitor's rate (within
    /// [`SAME_CLOCK`]) gives `ratio`. Any other clock (a monitor slower than the compositor's) gives
    /// `ratio × refresh rate × period`: the frames a second the ratio allows, spread over the ticks.
    fn per_tick(&self, period: i64) -> f64 {
        let hz = f64::from(self.refresh_hz);
        let ticks_per_second = UNITS_PER_SECOND / period as f64;
        if (ticks_per_second - hz).abs() <= SAME_CLOCK * hz {
            self.ratio
        } else {
            self.ratio * hz * period as f64 / UNITS_PER_SECOND
        }
    }

    /// The frames the ticks from the last one up to `now` are worth, and whether it is one tick (a plain step). Without a
    /// known period the elapsed time itself is counted (`ratio × refresh rate` frames a second).
    fn owed(&self, last: i64, now: i64, period: i64) -> (f64, bool) {
        let elapsed = (now - last).max(0) as f64;
        if period <= 0 {
            let frames = elapsed * self.ratio * f64::from(self.refresh_hz) / UNITS_PER_SECOND;
            return (frames, true);
        }
        // At least one tick: this call is one, even when the clock's time did not move.
        let ticks = (elapsed / period as f64).round().max(1.0);
        (ticks * self.per_tick(period), ticks == 1.0)
    }

    /// Whether the tick at `now` (QPC, 100 ns; `period`: the measured tick period, 100 ns) draws. `running`: the
    /// animation goes on after this tick; the tick that ends it (`false`) always draws, and the rule starts over from it.
    /// The first tick of a run draws at once.
    pub fn should_draw(&mut self, now: i64, period: i64, running: bool) -> bool {
        self.tick(now, period, running, false)
    }

    /// [`FrameLimit::should_draw`] for a tick that may have to draw whatever the plan says (`must`: a phase of the
    /// animation changes on it and the one that does it only runs on a drawn tick). Such a tick takes the frame it is
    /// owed, so the rhythm goes on from it with no frame drawn right after it.
    pub fn tick(&mut self, now: i64, period: i64, running: bool, must: bool) -> bool {
        if self.refresh_hz == 0 {
            return true;
        }
        let last = std::mem::replace(&mut self.last, running.then_some(now));
        let Some(last) = last.filter(|_| running) else {
            // The first tick after a rest, or the one that ends the run.
            self.credit = 0.0;
            return true;
        };
        let (owed, plain) = self.owed(last, now, period);
        self.credit += owed;
        let due = self.credit >= 1.0 - DUE_SLACK;
        if !due && !must {
            return false;
        }
        // A frame after a stall or a missed tick is late, and owes more than one: it is drawn once and the rhythm starts
        // over from it (no burst, and no short gap after the late frame).
        let rest = self.credit - 1.0;
        self.credit = if plain && (0.0..1.0 - DUE_SLACK).contains(&rest) {
            rest
        } else {
            0.0
        };
        true
    }
}

#[cfg(test)]
mod pace_tests;
#[cfg(test)]
mod tests;
