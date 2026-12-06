//! The 60 fps cap: the glass redraws at most `fps` times per second, however fast the mirror
//! delivers frames behind a live wallpaper, a game or a video.
//!
//! The rule is a minimum interval between two presents, with no timer running while nothing is
//! waiting:
//!
//! * a frame that arrives at least one interval after the last present is drawn at once (the
//!   first change after a pause is never delayed);
//! * a frame that arrives sooner is not drawn; the caller asks the event loop for ONE wake-up at
//!   the returned deadline (`ControlFlow::WaitUntil`), and the draw at the deadline takes the
//!   newest frame (every frame that arrived in between is already coalesced in the source's
//!   mailbox);
//! * with nothing arriving there is no deadline, so an idle desktop stays idle.

use std::time::{Duration, Instant};

/// What to do with a wake-up of the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Draw now.
    DrawNow,
    /// Do not draw; draw at this instant (one wake-up, then the cap is satisfied).
    WaitUntil(Instant),
}

/// The cap: no interval means no cap.
#[derive(Clone, Copy, Debug)]
pub struct FrameCap {
    interval: Option<Duration>,
    last_present: Option<Instant>,
}

impl FrameCap {
    /// At most `fps` presents per second; 0 switches the cap off.
    pub fn new(fps: u32) -> Self {
        Self {
            interval: (fps > 0).then(|| Duration::from_secs_f64(1.0 / f64::from(fps))),
            last_present: None,
        }
    }

    /// The minimum time between two presents; `None` without a cap.
    pub fn interval(&self) -> Option<Duration> {
        self.interval
    }

    /// Whether a frame that is ready at `now` may be drawn.
    pub fn decide(&self, now: Instant) -> Decision {
        match (self.interval, self.last_present) {
            (Some(interval), Some(last)) if now < last + interval => {
                Decision::WaitUntil(last + interval)
            }
            _ => Decision::DrawNow,
        }
    }

    /// Records a present at `now`.
    pub fn presented(&mut self, now: Instant) {
        self.last_present = Some(now);
    }
}

#[cfg(test)]
mod tests;
