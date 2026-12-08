//! The action entries (lock, sleep, sign out, restart, shut down, update actions) and their texts (§4.1, §7).

use crate::catalog::{Entry, Kind};
use crate::fold::fold;
use crate::intent::{Power, Target};

/// One action: the power value, its key, its name, its armed text and its search synonyms.
struct Action {
    power: Power,
    key: &'static str,
    name: &'static str,
    armed: &'static str,
    synonyms: &'static [&'static str],
}

const ACTIONS: [Action; 7] = [
    Action {
        power: Power::Lock,
        key: "act:lock",
        name: "Lock",
        armed: "Press Enter again to lock",
        synonyms: &["lock screen", "lock computer", "lock pc"],
    },
    Action {
        power: Power::Sleep,
        key: "act:sleep",
        name: "Sleep",
        armed: "Press Enter again to sleep",
        synonyms: &["suspend", "standby"],
    },
    Action {
        power: Power::SignOut,
        key: "act:signout",
        name: "Sign out",
        armed: "Press Enter again to sign out",
        synonyms: &["log off", "logoff", "log out", "logout", "sign off"],
    },
    Action {
        power: Power::Restart,
        key: "act:restart",
        name: "Restart",
        armed: "Press Enter again to restart",
        synonyms: &["reboot"],
    },
    Action {
        power: Power::ShutDown,
        key: "act:shutdown",
        name: "Shut down",
        armed: "Press Enter again to shut down",
        synonyms: &["shutdown", "power off", "power down", "turn off"],
    },
    Action {
        power: Power::UpdateRestart,
        key: "act:update-restart",
        name: "Update and restart",
        armed: "Press Enter again to update and restart",
        synonyms: &["update", "install updates", "update and reboot"],
    },
    Action {
        power: Power::UpdateShutDown,
        key: "act:update-shutdown",
        name: "Update and shut down",
        armed: "Press Enter again to update and shut down",
        synonyms: &["update", "install updates", "update and power off"],
    },
];

fn action(p: Power) -> &'static Action {
    ACTIONS
        .iter()
        .find(|a| a.power == p)
        .expect("every Power has an action")
}

/// The searchable actions, English names and synonyms. The entries carry an empty `Target::Path`: nothing is opened.
/// An action key always goes through `power_of` and never through `Intent::Open`, so that empty path is never
/// launched. The two update actions are always in the list; `rank` leaves them out while
/// no update is pending.
pub fn entries() -> Vec<Entry> {
    ACTIONS
        .iter()
        .map(|a| Entry {
            key: a.key.to_owned(),
            kind: Kind::Action,
            name: a.name.to_owned(),
            folded: fold(a.name),
            keywords: a.synonyms.iter().map(|s| fold(s)).collect(),
            detail: "Power".to_owned(),
            launch: Target::Path(String::new()),
            admin_path: None,
        })
        .collect()
}

/// The row text after the first Enter of an arming action ("Press Enter again to shut down").
pub fn armed_text(p: Power) -> &'static str {
    action(p).armed
}

/// The power action a catalog key stands for.
pub fn power_of(key: &str) -> Option<Power> {
    ACTIONS.iter().find(|a| a.key == key).map(|a| a.power)
}

/// Whether `p` exists only while updates are pending (§7.1).
pub fn is_update(p: Power) -> bool {
    matches!(p, Power::UpdateRestart | Power::UpdateShutDown)
}

#[cfg(test)]
mod tests;
