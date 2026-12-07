//! The pacing of the source: the frame cap and luma gate (`Throttle`) and the dock animation's deferred draw (`Animating`).

use std::time::Instant;

use dbb_win::backdrop::{Decision, FrameCap};

use super::{ANIMATION_FRAME_GRACE, SLACK};

// --- pacing ------------------------------------------------------------------------------------------------------------

/// What [`Throttle::request`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    /// Do it now (and call [`Throttle::done`]).
    Now,
    /// Not yet: one deadline exists now, at this instant.
    Later(Instant),
    /// A deadline already exists; whatever is waiting is taken when it passes (frames coalesce in the source's mailbox).
    Queued,
}

/// A minimum interval between two actions, with the semantics of `dbb_win::backdrop::pacing` (LB4):
///
/// * the first action after a pause is never delayed;
/// * an action that comes sooner than one interval after the last waits for **one** deadline, however many requests
///   come meanwhile, and takes the newest content when it runs;
/// * with nothing waiting there is no deadline: an idle desktop stays idle.
#[derive(Clone, Copy, Debug)]
pub struct Throttle {
    cap: FrameCap,
    waiting: Option<Instant>,
}

impl Throttle {
    /// At most `fps` actions per second; 0 means no limit.
    pub fn new(fps: u32) -> Self {
        Self {
            cap: FrameCap::new(fps),
            waiting: None,
        }
    }

    /// Something wants to run at `now`.
    pub fn request(&mut self, now: Instant) -> Go {
        if self.waiting.is_some() {
            return Go::Queued;
        }
        match self.cap.decide(now) {
            Decision::DrawNow => Go::Now,
            Decision::WaitUntil(deadline) => {
                self.waiting = Some(deadline);
                Go::Later(deadline)
            }
        }
    }

    /// The deadline of the waiting action, if one waits.
    pub fn deadline(&self) -> Option<Instant> {
        self.waiting
    }

    /// The waiting action may run at `now`.
    pub fn due(&self, now: Instant) -> bool {
        self.waiting.is_some_and(|d| now + SLACK >= d)
    }

    /// The action ran at `now`: the interval starts, nothing waits any more.
    pub fn done(&mut self, now: Instant) {
        self.cap.presented(now);
        self.waiting = None;
    }

    /// The waiting action is due at `now`: its deadline is spent (it never lingers in the past, which would keep the
    /// timer firing), and the caller runs it. `false` when nothing waits or it is not due yet.
    pub fn take_due(&mut self, now: Instant) -> bool {
        let due = self.due(now);
        if due {
            self.waiting = None;
        }
        due
    }

    /// Forget a waiting action (the source went away).
    pub fn cancel(&mut self) {
        self.waiting = None;
    }
}

/// What a dock animation means for the backdrop frames. The animation presents a frame at every compositor frame (at
/// every due one under a frame-rate limit; a tick it skips renews the grace period without presenting), so a backdrop
/// frame that arrives meanwhile is only uploaded and rides on the next of them. That tick may never come (the
/// animator was cancelled outside a frame: a slide cut, animations switched off, a drag cancelled), so the draw is also
/// owed at a deadline: the end of the grace period.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Animating {
    /// The animation is expected to present a frame before this instant.
    until: Option<Instant>,
    /// A backdrop frame was uploaded and not drawn: draw it at this instant if the animation has not by then.
    draw_due: Option<Instant>,
}

impl Animating {
    /// The animation presented a frame at `now` (`on`), or ended.
    pub(super) fn set(&mut self, on: bool, now: Instant) {
        self.until = on.then(|| now + ANIMATION_FRAME_GRACE);
        // A draw that is still owed stays owed: the last frame of the animation normally presents it (the deadline
        // then finds nothing new), and if it does not, the deadline does.
    }

    /// A backdrop frame was uploaded at `now`: `true` when the animation's next frame presents it (a deadline is kept
    /// for the case that frame never comes), `false` when it must be drawn now.
    pub(super) fn defers(&mut self, now: Instant) -> bool {
        match self.until {
            Some(until) if now < until => {
                self.draw_due = Some(until);
                true
            }
            _ => false,
        }
    }

    /// The instant a deferred draw is owed, if one is.
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.draw_due
    }

    /// The deferred draw is due at `now` and nothing presented it: `true` once, then the caller draws. While the
    /// animation still runs (its frames push `until` forward) the draw is deferred again instead.
    pub(super) fn take_due(&mut self, now: Instant) -> bool {
        let Some(due) = self.draw_due else {
            return false;
        };
        if now + SLACK < due {
            return false;
        }
        match self.until {
            Some(until) if now < until => {
                self.draw_due = Some(until);
                false
            }
            _ => {
                self.draw_due = None;
                true
            }
        }
    }
}
