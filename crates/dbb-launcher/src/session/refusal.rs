//! The "... anyway" row after the system refused a power action because another user is signed in (§7).
//!
//! `intent::Power` has no forced variants, so the forced action is modelled here: the row has its own key
//! (`act:restart-anyway`), the arming goes through `Nav` like any power row (the key maps to the plain action, which
//! arms first), and the session reports the second Enter as `Outcome::forced_power`.

use std::fmt;

use crate::actions;
use crate::catalog::Kind;
use crate::intent::Power;
use crate::view::{Row, Section};

/// Why the system refused a power action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// `ERROR_SHUTDOWN_USERS_LOGGED_ON`: another user is signed in to the PC.
    OthersSignedIn,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::OthersSignedIn => f.write_str("Someone else is still signed in to this PC."),
        }
    }
}

/// The refused action and the reason, kept for the life of the session.
#[derive(Clone, Copy, Debug)]
pub(super) struct Refused {
    pub(super) power: Power,
    pub(super) refusal: Refusal,
}

/// Whether the system can refuse `p` for another signed-in user (§7: restart, shut down, the two update rows).
pub(super) fn can_refuse(p: Power) -> bool {
    anyway_key(p).is_some()
}

fn anyway_key(p: Power) -> Option<&'static str> {
    Some(match p {
        Power::Restart => "act:restart-anyway",
        Power::ShutDown => "act:shutdown-anyway",
        Power::UpdateRestart => "act:update-restart-anyway",
        Power::UpdateShutDown => "act:update-shutdown-anyway",
        Power::Lock | Power::Sleep | Power::SignOut => return None,
    })
}

fn label(p: Power) -> &'static str {
    match p {
        Power::Restart => "Restart anyway",
        Power::ShutDown => "Shut down anyway",
        Power::UpdateRestart => "Update and restart anyway",
        _ => "Update and shut down anyway",
    }
}

/// The plain action behind an "anyway" key.
pub(super) fn anyway_power(key: &str) -> Option<Power> {
    [
        Power::Restart,
        Power::ShutDown,
        Power::UpdateRestart,
        Power::UpdateShutDown,
    ]
    .into_iter()
    .find(|p| anyway_key(*p) == Some(key))
}

/// What `Nav` asks for a row key: the catalog actions, and the "anyway" keys as their plain action (all arm first).
pub(super) fn power_of(key: &str) -> Option<Power> {
    actions::power_of(key).or_else(|| anyway_power(key))
}

impl Refused {
    /// The row: the action's name with "anyway", the reason as its second text.
    pub(super) fn row(&self) -> Row {
        Row {
            section: Section::Actions,
            key: anyway_key(self.power).unwrap_or_default().to_owned(),
            kind: Kind::Action,
            title: label(self.power).to_owned(),
            detail: self.refusal.to_string(),
            icon: None,
            armed: false,
        }
    }

    /// The row's second text while it waits for its second Enter.
    pub(super) fn armed_detail(&self) -> String {
        format!(
            "{} Press Enter again to {}.",
            self.refusal,
            label(self.power).to_lowercase()
        )
    }
}
