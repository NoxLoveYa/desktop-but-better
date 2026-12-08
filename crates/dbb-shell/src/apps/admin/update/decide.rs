//! When the shell reinstalls the admin helper by itself (docs/window-switching.md 2.8, "Setup and removal"). Pure: the facts
//! are gathered by [`super`], the answer is one of four.

use super::declined::Hash;

/// What is known when the shell decides. The file facts are read on a worker; `fullscreen` and `protocol_current` come
/// from the app.
#[derive(Clone, Copy, Debug)]
pub struct Facts {
    /// The helper is set up: its registration is readable and the installed copy exists.
    pub installed: bool,
    /// The installed copy equals the `dbb-admin-helper.exe` next to the shell, byte for byte (`None`: one cannot be read).
    pub bytes_equal: Option<bool>,
    /// The registration names this `dbb-shell.exe` (`None`: there is no registration).
    pub client_matches: Option<bool>,
    /// The Hello handshake did not say the helper speaks another protocol version.
    pub protocol_current: bool,
    /// The SHA-256 of the helper file next to the shell, read only when there is a [`reason`] (`None`: not read, or it
    /// cannot be read, so there is nothing to install).
    pub shipped: Option<Hash>,
    /// The hash of the helper file the user already turned down (a cancelled prompt or a failed run); read with `shipped`.
    pub declined: Option<Hash>,
    /// A fullscreen app is in front on some monitor, or no verdict was made yet.
    pub fullscreen: bool,
}

/// Why the helper has to be installed again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The setting is on and no helper is installed.
    NotInstalled,
    /// The installed copy differs from the one that ships with this program.
    OutOfDate,
    /// The registration names another `dbb-shell.exe`: the helper would refuse this one.
    OtherClient,
    /// The helper speaks another protocol version and is not known to be the shipped file (a backstop to
    /// [`Reason::OutOfDate`], which catches the same helper by its bytes).
    OtherProtocol,
}

impl Reason {
    /// For the log line.
    pub fn label(self) -> &'static str {
        match self {
            Self::NotInstalled => "not installed",
            Self::OutOfDate => "the installed copy differs from the shipped one",
            Self::OtherClient => "registered for another dbb-shell.exe",
            Self::OtherProtocol => "another protocol version",
        }
    }
}

/// What to do now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Nothing to install, or nothing to install it from.
    Nothing,
    /// Needed, but this helper file was already turned down: no prompt until it changes (the next version).
    Declined(Reason),
    /// Needed, but a fullscreen app is in front: the prompt (secure desktop) would pull it out. Wait for it to leave.
    Wait(Reason),
    /// Needed: start the elevated install.
    Prompt(Reason),
}

/// Why the helper must be installed again, if it must. The first that holds, in the order of the settings window's lines.
pub fn reason(f: &Facts) -> Option<Reason> {
    if !f.installed {
        Some(Reason::NotInstalled)
    } else if f.bytes_equal == Some(false) {
        Some(Reason::OutOfDate)
    } else if f.client_matches == Some(false) {
        Some(Reason::OtherClient)
    } else if !f.protocol_current && f.bytes_equal != Some(true) {
        // Not when the installed copy already is the shipped file: installing the same bytes again cannot change what it
        // says, and the prompt would come back at every start (see [`shipped_is_stale`]).
        Some(Reason::OtherProtocol)
    } else {
        None
    }
}

/// The helper is the shipped file, byte for byte, and still speaks another protocol than this program: the file next to
/// the shell is itself out of date (a partial rebuild), and no reinstall can help. No reason, so no prompt; the caller says
/// so in the log, once.
pub fn shipped_is_stale(f: &Facts) -> bool {
    !f.protocol_current && reason(f).is_none()
}

/// The decision: nothing, skip (turned down for this helper file), wait (fullscreen) or prompt.
pub fn decide(f: &Facts) -> Decision {
    let Some(shipped) = f.shipped else {
        return Decision::Nothing;
    };
    let Some(reason) = reason(f) else {
        return Decision::Nothing;
    };
    if f.declined == Some(shipped) {
        Decision::Declined(reason)
    } else if f.fullscreen {
        Decision::Wait(reason)
    } else {
        Decision::Prompt(reason)
    }
}

#[cfg(test)]
mod tests;
