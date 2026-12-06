//! The quiet spell after a check said same pixels: which frames are dropped unchecked, and the newest of them kept until
//! its interval is over ([Recheck]). Pure bookkeeping; the feed does the timer and the pixels.

use crate::backdrop::geometry::Region;

/// Whether a frame is dropped without a pixel check: a check said "same pixels" at `quiet.0` (a frame timestamp, 100 ns
/// units) for `quiet.1`, and `now` is less than `interval` after it. Never for the first frame, while a tap wants every
/// frame, for another region than the one that was quiet, with no interval (`<= 0`), or when the clock went backwards
/// (those frames are checked). The first frame at or past the interval is checked again.
pub fn skips_probe(
    quiet: Option<(i64, Region)>,
    now: i64,
    region: Region,
    first: bool,
    tap: bool,
    interval: i64,
) -> bool {
    !first
        && !tap
        && interval > 0
        && matches!(quiet, Some((at, quiet_region)) if quiet_region == region && now >= at && now - at < interval)
}

/// What to do when the timer of a [`Recheck`] fires.
#[derive(Debug, PartialEq, Eq)]
pub enum Due<T> {
    /// No frame waits (a frame was handled meanwhile, or the call is a stale one).
    Nothing,
    /// A frame waits but its time has not come: arm the timer again for this many 100 ns.
    Wait(i64),
    /// The frame to handle now, as if checked normally.
    Check(T),
    /// A quiet spell ([`Recheck::on_quiet`]) is over and no frame was kept: nothing to check.
    Elapsed,
}

/// The newest frame that [`skips_probe`] dropped unchecked, kept until the recheck interval is over.
///
/// The capture sends frames only when the picture changes. A frame dropped unchecked that is not followed by another
/// one would otherwise never reach the glass if its picture differs from the published one. So the feed keeps the
/// newest dropped frame and arms a one-shot timer for the end of the interval ([`on_skip`](Self::on_skip)); when it
/// fires ([`on_deadline`](Self::on_deadline)) the frame is checked and published like a frame that just arrived. Any
/// frame that gets checked on its own ([`on_frame`](Self::on_frame)) shows newer pixels and replaces it. Pure: the
/// feed does the timer and the pixels. `T` is whatever the feed needs to handle the frame later.
#[derive(Debug)]
pub struct Recheck<T> {
    held: Option<(T, i64)>,
    /// The end of a quiet spell that no frame is kept for ([`on_quiet`](Self::on_quiet)).
    quiet_until: Option<i64>,
    /// A timer is armed (or its callback is on its way).
    armed: bool,
}

impl<T> Default for Recheck<T> {
    fn default() -> Self {
        Self {
            held: None,
            quiet_until: None,
            armed: false,
        }
    }
}

impl<T> Recheck<T> {
    /// A frame was dropped unchecked at `now`: keep it (an older one is replaced) to be checked at `deadline` (the end
    /// of the interval, same clock as `now`). Returns the delay in 100 ns to arm the timer for, when no timer is armed.
    pub fn on_skip(&mut self, frame: T, deadline: i64, now: i64) -> Option<i64> {
        self.held = Some((frame, deadline));
        if self.armed {
            None
        } else {
            self.armed = true;
            Some((deadline - now).max(1))
        }
    }

    /// A check said "same pixels" and the quiet spell ends at `deadline` (same clock as `now`), whether or not a frame
    /// is kept for it by then: the timer fires at the end ([`Due::Elapsed`] when none is). Returns the delay in 100 ns
    /// to arm the timer for, when no timer is armed.
    pub fn on_quiet(&mut self, deadline: i64, now: i64) -> Option<i64> {
        self.quiet_until = Some(deadline);
        if self.armed {
            None
        } else {
            self.armed = true;
            Some((deadline - now).max(1))
        }
    }

    /// The timer fired at `now`.
    pub fn on_deadline(&mut self, now: i64) -> Due<T> {
        match self.held.take() {
            None => self.on_quiet_deadline(now),
            Some((frame, deadline)) if now >= deadline => {
                self.armed = false;
                self.quiet_until = None;
                Due::Check(frame)
            }
            Some(held) => {
                // Fired early, or for a frame that is gone and replaced by a newer one: wait for the right time.
                let wait = held.1 - now;
                self.held = Some(held);
                Due::Wait(wait)
            }
        }
    }

    /// The timer fired with no frame kept.
    fn on_quiet_deadline(&mut self, now: i64) -> Due<T> {
        match self.quiet_until {
            Some(until) if now < until => Due::Wait(until - now),
            Some(_) => {
                self.armed = false;
                self.quiet_until = None;
                Due::Elapsed
            }
            None => {
                self.armed = false;
                Due::Nothing
            }
        }
    }

    /// A frame is checked on its own (or the feed restarts): the kept frame is stale. Returns whether a timer is armed
    /// (the caller disarms it; a callback already on its way finds nothing).
    pub fn on_frame(&mut self) -> bool {
        self.held = None;
        self.quiet_until = None;
        std::mem::take(&mut self.armed)
    }

    /// A frame is kept.
    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }
}
