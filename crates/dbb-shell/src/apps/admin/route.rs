//! Which path a window takes (docs/window-switching.md 2.8). Pure.

use dbb_admin_helper::protocol::{Flags, Status};

use super::{HelperState, Hwnd};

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
/// front or as the target (a kernel anti-cheat may read the attach as tampering). `front` is the foreground window the
/// fullscreen answers were read on (`0`: none, so there is no front thread to join); the request carries it, and the helper
/// joins only while it still is in front. The helper itself leaves out a hung thread.
///
/// Coupling with the helper (`ops::decide`, `front_fullscreen`): the helper cannot read "fullscreen"; it guesses that the
/// front window of a request is a fullscreen app exactly when the request names one (`front_for_request` != 0) while
/// `join_front` is off. That holds here because `join_front` is off with `attach` on and a front window only for a
/// fullscreen front. A new reason to switch `join_front` off must be told to the helper some other way.
pub fn join_flags(
    attach: bool,
    front: Hwnd,
    front_fullscreen: bool,
    target_fullscreen: bool,
) -> Flags {
    Flags {
        join_front: attach && front != 0 && !front_fullscreen,
        join_target: attach && !target_fullscreen,
    }
}

/// The front window a request names: the one the flags were judged on, and `0` when the flags allow no join at all (the
/// helper then has nothing to compare).
pub fn front_for_request(flags: Flags, front: Hwnd) -> i64 {
    if flags.join_front || flags.join_target {
        front as i64
    } else {
        0
    }
}

/// Whether the Restore of a minimised window follows an Activate reply: only when the activation took the foreground. A
/// refused one only raised the window without activation, and a `SW_RESTORE` would activate it (and flash its button, which
/// reveals the hidden Windows taskbar); the helper already queued `SW_SHOWNOACTIVATE` for it in that case
/// (docs/window-switching.md 2.8).
pub fn restore_follows(activate: Status) -> bool {
    activate == Status::Ok
}

/// Whether a start whose pipe has not appeared yet runs the task a second time: once, when `since_run_ms` (since the first
/// `schtasks /Run`) reached [`RERUN_AFTER_MS`] and `already` is false. The first run may have been refused or lost (a stale
/// instance still ending), and nothing else would start the helper before the wait for the pipe ends.
pub fn should_rerun_task(since_run_ms: u64, already: bool) -> bool {
    !already && since_run_ms >= RERUN_AFTER_MS
}

/// How long the pipe may stay missing after the task was run before the task is run once more.
pub const RERUN_AFTER_MS: u64 = 1000;

/// When a failed helper may be started again: not within `COOLDOWN_MS` of the last failed start, unless something asked
/// for it that is not a click (the setting, a display or session change: `force`).
pub fn may_start(force: bool, ms_since_failure: Option<u64>) -> bool {
    force || ms_since_failure.is_none_or(|ms| ms >= COOLDOWN_MS)
}

/// A click on an elevated window while the helper is not running starts it again at most this often.
pub const COOLDOWN_MS: u64 = 10_000;

#[cfg(test)]
mod tests;
