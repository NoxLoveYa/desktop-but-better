//! The state of the administrator helper in the window (docs/window-switching.md 2.8, `apps.admin_windows`): off, on, or
//! out of date. The window opens with a line when the setting and what is installed disagree; the toggle itself shows on and
//! off. Pure.

use dbb_admin_helper::state::Status as Installed;

use crate::ui::Status;

/// The line to show when the window opens, for the setting and the installed helper. `None` when they agree and the helper
/// is current.
pub fn note(setting_on: bool, installed: Installed) -> Option<Status> {
    let (text, error) = match (setting_on, installed) {
        (true, Installed::OutOfDate) => (
            "The admin helper is out of date. Switch \"Control admin windows\" off and on again to update it.",
            true,
        ),
        (true, Installed::Off) => (
            "\"Control admin windows\" is on, but the admin helper is not installed. Switch it off and on again to install it.",
            true,
        ),
        (false, Installed::On | Installed::OutOfDate) => (
            "The admin helper is still installed. Switch \"Control admin windows\" on and off again to remove it.",
            false,
        ),
        (true, Installed::On) | (false, Installed::Off) => return None,
    };
    Some(Status {
        text: text.to_string(),
        error,
    })
}

/// The line for the end of a request to install (`on`) or remove the helper (`result` of the elevated run).
pub fn done(on: bool, result: &Result<(), String>) -> Status {
    match result {
        Ok(()) if on => Status {
            text: "The admin helper is installed and on. Windows of administrator programs can now be brought to the front.".into(),
            error: false,
        },
        Ok(()) => Status {
            text: "The admin helper is removed.".into(),
            error: false,
        },
        Err(e) => Status {
            text: format!(
                "Could not {} the admin helper: {e}",
                if on { "install" } else { "remove" }
            ),
            error: true,
        },
    }
}

#[cfg(test)]
mod tests;
