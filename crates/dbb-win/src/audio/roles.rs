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

#[cfg(test)]
mod tests;
