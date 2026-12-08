//! Whether a tick of the frame clock draws a dock (pure: no window, no clock). `View::on_frame` calls [`draws`] with what
//! the animator and the two slides say after the tick; the tests run the same function.
//!
//! The animators advance on every tick, the frame limit ([`FrameLimit`]) lets some of them skip the draw. A skipped tick
//! must never be one that a slide changes phase on: the phase steps (`View::step_slide`, `View::step_hide`) run in the
//! drawn part of a frame, and the tick on which a run ends can be the last one the clock delivers (another animation that
//! keeps it running may be cancelled by code outside a frame before the next tick, the animator is then idle and the
//! clock parks). A phase that is due therefore always draws.

use crate::anim::FrameLimit;

/// What the dock's two slides are doing at a tick, read after the animator advanced.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Phases {
    /// A slide to another monitor is on (`View::slide` is set).
    pub slide: bool,
    /// Its run (`SLIDE`) is still going.
    pub slide_running: bool,
    /// The auto-hide rule is revealing or hiding (`View::is_sliding`).
    pub hide: bool,
    /// Its run (`HIDE`) is still going.
    pub hide_running: bool,
}

impl Phases {
    /// A slide whose run has ended and whose phase has not been stepped yet: the next step changes the phase (or finishes
    /// the slide, which is what moves the window to its place and tells the rule).
    pub(super) fn due(self) -> bool {
        (self.slide && !self.slide_running) || (self.hide && !self.hide_running)
    }
}

/// Whether the tick at `now` draws. `running`: some animation of the dock goes on after this tick (the one that ends the
/// last run always draws, see [`FrameLimit`]); `phases`: a due phase draws whatever the limit plans.
pub(super) fn draws(
    limit: &mut FrameLimit,
    now: i64,
    period: i64,
    running: bool,
    phases: Phases,
) -> bool {
    limit.tick(now, period, running, phases.due())
}

#[cfg(test)]
mod tests;
