//! Which default roles a switch of the default device moves (`docs/audio-items.md` 4.3). Pure.

use windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia, ERole};

/// The roles to give the new default device. Console and multimedia always move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Roles {
    /// Communications moves too: the user had not split it from console.
    pub communications: bool,
}

impl Roles {
    /// The roles in the order they are set: console, multimedia, then communications when it moves.
    pub fn list(self) -> Vec<ERole> {
        let mut roles = vec![eConsole, eMultimedia];
        if self.communications {
            roles.push(eCommunications);
        }
        roles
    }
}

/// The roles a switch sets, from the ids of the console and communications defaults before it (`None`: no such
/// default). Communications moves when it was on the console device (nothing was split), or when it had no device.
/// A communications default on another device is a split the user made on purpose: it stays.
pub fn roles_to_set(old_console: Option<&str>, old_comms: Option<&str>) -> Roles {
    Roles {
        communications: old_comms.is_none() || old_comms == old_console,
    }
}

/// One role a switch moves and the device that held it before (`None`: it had none).
pub type Step = (ERole, Option<String>);

impl Roles {
    /// The roles in the order they are set, each with its default before the switch (`previous` reads it).
    pub fn steps(self, previous: impl Fn(ERole) -> Option<String>) -> Vec<Step> {
        self.list().into_iter().map(|r| (r, previous(r))).collect()
    }
}

/// Gives `id` every role of `steps` through `set`, in order, all or nothing: when a role fails, the roles already moved
/// go back to their previous device (`set` again; a role that had none stays, and an error of the undo is ignored),
/// and the error of the failed role is the result. So a failed switch never leaves the roles split between two devices.
pub fn apply<E>(
    id: &str,
    steps: &[Step],
    mut set: impl FnMut(&str, ERole) -> Result<(), E>,
) -> Result<(), E> {
    for (done, (role, _)) in steps.iter().enumerate() {
        if let Err(e) = set(id, *role) {
            for (role, before) in &steps[..done] {
                if let Some(before) = before.as_deref().filter(|b| *b != id) {
                    let _ = set(before, *role);
                }
            }
            return Err(e);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
