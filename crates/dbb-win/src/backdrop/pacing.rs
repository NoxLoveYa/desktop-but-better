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
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_first_frame_and_the_first_after_a_pause_draw_at_once() {
        let t0 = Instant::now();
        let mut cap = FrameCap::new(60);
        assert_eq!(cap.decide(t0), Decision::DrawNow);
        cap.presented(t0);
        // Well after one interval: no delay.
        assert_eq!(cap.decide(t0 + ms(40)), Decision::DrawNow);
    }

    #[test]
    fn a_fast_source_is_held_to_one_deadline_per_interval() {
        let t0 = Instant::now();
        let mut cap = FrameCap::new(60);
        cap.presented(t0);
        let interval = cap.interval().expect("capped");
        // A 280 fps source: frames at 3.57 ms steps all get the same deadline.
        for i in 1..4 {
            let now = t0 + Duration::from_micros(3571 * i);
            assert_eq!(cap.decide(now), Decision::WaitUntil(t0 + interval));
        }
        // At the deadline the draw is allowed, and the next one is a full interval away.
        assert_eq!(cap.decide(t0 + interval), Decision::DrawNow);
        cap.presented(t0 + interval);
        assert_eq!(
            cap.decide(t0 + interval + ms(1)),
            Decision::WaitUntil(t0 + interval * 2)
        );
    }

    #[test]
    fn rate_over_a_second_never_exceeds_the_cap() {
        let t0 = Instant::now();
        let mut cap = FrameCap::new(60);
        let mut drawn = 0u32;
        // 280 Hz source for one second; a wake-up at each deadline.
        let mut now = t0;
        while now < t0 + ms(1000) {
            let next_event = match cap.decide(now) {
                Decision::DrawNow => {
                    cap.presented(now);
                    drawn += 1;
                    now + Duration::from_micros(3571)
                }
                Decision::WaitUntil(deadline) => deadline,
            };
            now = next_event.max(now + Duration::from_micros(1));
        }
        assert!((59..=61).contains(&drawn), "{drawn}");
    }

    #[test]
    fn zero_means_no_cap() {
        let t0 = Instant::now();
        let mut cap = FrameCap::new(0);
        assert!(cap.interval().is_none());
        cap.presented(t0);
        assert_eq!(cap.decide(t0), Decision::DrawNow);
    }
}
