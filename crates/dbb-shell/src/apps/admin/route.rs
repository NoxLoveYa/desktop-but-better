//! Which path a window takes (docs/window-switching.md 2.8). Pure.

use dbb_admin_helper::protocol::Flags;

use super::HelperState;

/// Where an activation or a minimise goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The shell's own calls, as for every window.
    Normal,
    /// The admin helper, which runs elevated and so is not stopped by User Interface Privilege Isolation.
    Helper,
}

/// Only a window of an elevated process, and only while the helper is connected and current, goes to the helper. Every other
/// case (a normal window, the helper off, missing, out of date, refused, or not running) is today's path: for an elevated
/// window that is Windows' refusal, with one log line naming it.
pub fn route(elevated: bool, helper: HelperState) -> Route {
    if elevated && helper == HelperState::Ready {
        Route::Helper
    } else {
        Route::Normal
    }
}

/// What the helper may join for one activation (docs/window-switching.md 2.5 step 4): nothing unless the input that entitles
/// us is still the last one (`attach`: the same rule as the normal raise), and never the thread of a fullscreen app, in
/// front or as the target (a kernel anti-cheat may read the attach as tampering). The helper itself leaves out a hung thread.
pub fn join_flags(attach: bool, front_fullscreen: bool, target_fullscreen: bool) -> Flags {
    Flags {
        join_front: attach && !front_fullscreen,
        join_target: attach && !target_fullscreen,
    }
}

/// When a failed helper may be started again: not within `COOLDOWN_MS` of the last failed start, unless something asked
/// for it that is not a click (the setting, a display or session change: `force`).
pub fn may_start(force: bool, ms_since_failure: Option<u64>) -> bool {
    force || ms_since_failure.is_none_or(|ms| ms >= COOLDOWN_MS)
}

/// A click on an elevated window while the helper is not running starts it again at most this often.
pub const COOLDOWN_MS: u64 = 10_000;

#[cfg(test)]
mod tests;
