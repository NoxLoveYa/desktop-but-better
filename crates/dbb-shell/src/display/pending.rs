//! The state of a display mode change from the click to the answer (`docs/display-item.md` 6.3): pure, so the rules are
//! tested without a screen. `super` keeps one in a static (the popover, the confirmation popup and the app all reach it
//! from the UI thread); the app turns its answers into jobs, a timer and a popup.
//!
//! ```text
//! Idle --request--> Applying --applied(ok)--> Pending --keep--> Idle
//!                       |                        |
//!                       +--applied(error)--> Idle +--revert / timer / quit--> Reverting --reverted--> Idle
//! ```
//!
//! One change at a time: while the stage is not `Idle` a second request is refused (the popover shows its mode rows
//! disabled with "Keep or revert the last change first"). The setting `top_bar.display` is not an input: turning it off
//! leaves the stage alone, and the revert still runs (`super::service_wanted`).

use std::time::{Duration, Instant};

use dbb_win::display::Topology;

/// A WM_TIMER may arrive a little before the deadline it was set for; this much early still counts as the deadline.
const EARLY: Duration = Duration::from_millis(100);

/// Where a mode change stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Idle,
    /// `Job::Topology` was sent; its outcome has not come.
    Applying(Topology),
    /// The new mode is on and the old configuration is saved by the worker: the user keeps it or it is reverted at
    /// `deadline`.
    Pending { mode: Topology, deadline: Instant },
    /// `Job::Revert` was sent; its outcome has not come.
    Reverting,
}

/// A request that cannot start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Another change is applying, waits for the answer or is being reverted.
    Busy,
    /// The control worker could not take the job (it was never started, or no thread could be made).
    Unavailable,
}

/// What an `Applied` outcome means for the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    /// The mode is on: arm the revert timer for `deadline` and open the confirmation.
    Confirm { deadline: Instant },
    /// Windows refused: no confirmation; the popover shows the error once.
    Failed,
    /// Nobody asked for it (or it was answered already): nothing to do.
    Ignored,
}

/// What the quit path does next while it waits for the screens to be back as they were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuitStep {
    /// Nothing is pending: quit.
    Done,
    /// A mode waits for its answer: revert it now.
    SendRevert,
    /// An outcome is on its way (the apply or the revert): wait for it.
    Wait,
}

/// A mode change in progress.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pending {
    stage: Stage,
}

impl Pending {
    pub const fn new() -> Self {
        Self { stage: Stage::Idle }
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// A change is in progress (or waits for its answer): no second one starts, and the display service stays up.
    pub fn busy(&self) -> bool {
        self.stage != Stage::Idle
    }

    /// The revert deadline, while the new mode waits for its answer.
    pub fn deadline(&self) -> Option<Instant> {
        match self.stage {
            Stage::Pending { deadline, .. } => Some(deadline),
            _ => None,
        }
    }

    /// The user asked for `mode`: the caller sends `Job::Topology(mode)` when this says `Ok`.
    pub fn request(&mut self, mode: Topology) -> Result<(), Refused> {
        if self.busy() {
            return Err(Refused::Busy);
        }
        self.stage = Stage::Applying(mode);
        Ok(())
    }

    /// The job of [`Pending::request`] could not be sent (the service is gone): nothing was applied.
    pub fn not_sent(&mut self) {
        if matches!(self.stage, Stage::Applying(_)) {
            self.stage = Stage::Idle;
        }
    }

    /// `Outcome::Applied`: `ok` says the system took the mode. `now`: when the revert timer starts.
    pub fn applied(&mut self, mode: Topology, ok: bool, now: Instant, wait: Duration) -> Applied {
        if self.stage != Stage::Applying(mode) {
            return Applied::Ignored;
        }
        if !ok {
            self.stage = Stage::Idle;
            return Applied::Failed;
        }
        let deadline = now + wait;
        self.stage = Stage::Pending { mode, deadline };
        Applied::Confirm { deadline }
    }

    /// The user kept the new mode (or Enter): the saved configuration is not needed. `false`: nothing waited.
    pub fn keep(&mut self) -> bool {
        if matches!(self.stage, Stage::Pending { .. }) {
            self.stage = Stage::Idle;
            return true;
        }
        false
    }

    /// The user reverted (button, Esc) or the app quits: the caller sends `Job::Revert` when this says `true`.
    pub fn revert(&mut self) -> bool {
        if matches!(self.stage, Stage::Pending { .. }) {
            self.stage = Stage::Reverting;
            return true;
        }
        false
    }

    /// The revert timer fired. A message of a timer that was killed (it may already be queued) or of an earlier change
    /// arrives before this change's deadline and does nothing.
    pub fn timeout(&mut self, now: Instant) -> bool {
        match self.stage {
            Stage::Pending { deadline, .. } if now + EARLY >= deadline => self.revert(),
            _ => false,
        }
    }

    /// `Outcome::Reverted`, whatever its result: the worker holds nothing any more.
    pub fn reverted(&mut self) {
        if self.stage == Stage::Reverting {
            self.stage = Stage::Idle;
        }
    }

    /// What the quit path does now.
    pub fn quit_step(&self) -> QuitStep {
        match self.stage {
            Stage::Idle => QuitStep::Done,
            Stage::Pending { .. } => QuitStep::SendRevert,
            Stage::Applying(_) | Stage::Reverting => QuitStep::Wait,
        }
    }
}

#[cfg(test)]
mod tests;
