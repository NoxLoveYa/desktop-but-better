//! Which path a window takes (docs/window-switching.md 2.8). Pure.

use super::HelperState;

/// Where an activation or a minimise goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The shell's own calls, as for every window.
    Normal,
    /// The admin helper, which runs elevated and so is not stopped by User Interface Privilege Isolation.
    Helper,
}

/// Which window of an activation is elevated: the one the user chose, or the one in front (whose thread our attach cannot
/// join and whose input drops our keys: User Interface Privilege Isolation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Elevated {
    /// The target window's process, by its id.
    Target(u32),
    /// The foreground window's process.
    Front(u32),
}

/// The elevated party of an activation, from the elevated process of the target and of the foreground window (each `None`
/// when that window is not elevated, or there is none). The target comes first: it is the one the user asked for.
pub fn elevated_party(target: Option<u32>, front: Option<u32>) -> Option<Elevated> {
    target
        .map(Elevated::Target)
        .or_else(|| front.map(Elevated::Front))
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
