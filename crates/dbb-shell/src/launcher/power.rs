//! Power actions and what happens when Windows refuses one (`docs/start-launcher.md` 7).
//!
//! * A power intent runs on a worker **after the panel closed** (`session::perform` blocks; Sleep returns only after
//!   the PC has resumed). While the panel is open the action waits here and starts when `Launcher::panel_closed` runs.
//! * The first attempt never forces. `perform` answers `OthersSignedIn` when another user is signed in, and
//!   `Scheduled` when a shutdown is already scheduled. Either is handed back to the app as
//!   `AppRequest::PowerRefused(Refusal)` (one `warn` line); the app opens the launcher, whose panel reads
//!   [`Refusal`] through `Launcher::refusal` and shows its text (`PowerError`'s `Display`). For `OthersSignedIn` it
//!   also shows an armed "... anyway" row, and the second Enter calls `Launcher::execute_anyway`.
//! * `execute_anyway` is the only way to a forced action, and it works only for the action a refusal named, once:
//!   a plain intent can never force, and no "anyway" action exists before the plain one was refused.
//! * The refusal is shown at one open (the one that follows it) and is gone at the next; it also expires.

use std::time::{Duration, Instant};

use dbb_launcher::intent::Power;
use dbb_win::session::{PowerAction, PowerError};

/// How long a refusal waits for the panel to show it.
const EXPIRES: Duration = Duration::from_secs(5 * 60);

/// Why a restart or shutdown was not started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RefusalKind {
    /// Other users are signed in to this PC: an "... anyway" row is offered.
    OthersSignedIn,
    /// A shutdown is already scheduled: the request was not made, nothing to force.
    Scheduled,
}

/// A refused power action, for the panel to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    /// The plain action the user asked for (`Restart`, `ShutDown`, `UpdateRestart`, `UpdateShutDown`).
    pub action: Power,
    pub kind: RefusalKind,
    /// The text to show: "Someone else is still signed in to this PC." or "A shutdown is already scheduled.".
    pub text: String,
}

impl Refusal {
    /// Whether the panel offers the armed "... anyway" row.
    pub(crate) fn offers_anyway(&self) -> bool {
        self.kind == RefusalKind::OthersSignedIn
    }
}

/// The `dbb_win` action of a panel power value (`dbb-win` does not know `dbb-launcher`).
pub(super) fn action_of(power: Power) -> PowerAction {
    match power {
        Power::Lock => PowerAction::Lock,
        Power::Sleep => PowerAction::Sleep,
        Power::SignOut => PowerAction::SignOut,
        Power::Restart => PowerAction::Restart,
        Power::ShutDown => PowerAction::ShutDown,
        Power::UpdateRestart => PowerAction::UpdateRestart,
        Power::UpdateShutDown => PowerAction::UpdateShutDown,
    }
}

/// What a failed `perform` of `action` means for the panel: a [`Refusal`] for the two refusals it can act on, `None`
/// for any other failure (one `warn` line, nothing shown). The "anyway" twin cannot be refused for other users, but
/// can find a scheduled shutdown.
pub(super) fn refusal_of(action: Power, error: &PowerError) -> Option<Refusal> {
    let kind = match error {
        PowerError::OthersSignedIn => RefusalKind::OthersSignedIn,
        PowerError::Scheduled => RefusalKind::Scheduled,
        PowerError::Other(_) => return None,
    };
    Some(Refusal {
        action,
        kind,
        text: error.to_string(),
    })
}

/// A refusal on its way to the panel.
#[derive(Debug)]
struct Held {
    refusal: Refusal,
    at: Instant,
    /// A panel opened since and could read it.
    shown: bool,
}

/// The power actions that wait for the panel to close, and the refusal the panel may show.
#[derive(Debug, Default)]
pub(super) struct PowerState {
    panel_open: bool,
    /// The action the user picked while the panel is still open, with the plain action it stands for.
    queued: Option<(Power, PowerAction)>,
    held: Option<Held>,
}

impl PowerState {
    /// A panel opened at `now`. The refusal that is waiting for it stays for this open; one that an earlier open
    /// already showed (or that expired) is gone.
    pub(super) fn opened(&mut self, now: Instant) {
        self.panel_open = true;
        match &mut self.held {
            Some(h) if !h.shown && now.saturating_duration_since(h.at) < EXPIRES => h.shown = true,
            _ => self.held = None,
        }
    }

    /// The panel closed: the action that waited for it, to start now.
    pub(super) fn closed(&mut self) -> Option<(Power, PowerAction)> {
        self.panel_open = false;
        self.queued.take()
    }

    /// Whether `action` may start now (the panel is closed). When the panel is open it is queued and `false`.
    pub(super) fn may_start(&mut self, power: Power, action: PowerAction) -> bool {
        if self.panel_open {
            self.queued = Some((power, action));
            return false;
        }
        true
    }

    /// A refusal arrived at `now`; it replaces an earlier one.
    pub(super) fn refused(&mut self, refusal: Refusal, now: Instant) {
        self.held = Some(Held {
            refusal,
            at: now,
            shown: false,
        });
    }

    /// The refusal the panel shows at this open, if any.
    pub(super) fn refusal(&self, now: Instant) -> Option<&Refusal> {
        self.held
            .as_ref()
            .filter(|h| now.saturating_duration_since(h.at) < EXPIRES)
            .map(|h| &h.refusal)
    }

    /// The "anyway" twin to run for `power`: only when a refusal of exactly this action for other users is held, and
    /// only once (the refusal is used up). `None` for everything else.
    pub(super) fn take_anyway(&mut self, power: Power, now: Instant) -> Option<PowerAction> {
        let ok = self
            .refusal(now)
            .is_some_and(|r| r.offers_anyway() && r.action == power);
        if !ok {
            return None;
        }
        self.held = None;
        action_of(power).anyway()
    }

    /// A plain action starts: an old refusal no longer applies.
    pub(super) fn forget_refusal(&mut self) {
        self.held = None;
    }
}

#[cfg(test)]
mod tests;
