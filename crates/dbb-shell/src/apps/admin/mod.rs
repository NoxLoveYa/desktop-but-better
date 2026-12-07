//! Windows of elevated (administrator) programs (docs/window-switching.md 2.8).
//!
//! Why they need their own path: User Interface Privilege Isolation stops a medium-integrity program from sending window
//! messages to, attaching its input to, or (in practice) activating a window of a higher-integrity program, so the shell's own
//! calls on Task Manager are refused (`ShowWindowAsync` and `AttachThreadInput` fail; the plain `SetForegroundWindow` is
//! refused). The opt-in helper (`dbb-admin-helper`, started elevated by a Task Scheduler task, only while
//! `apps.admin_windows` is on) makes the same calls from a high-integrity process.
//!
//! The shell decides per window ([`elevation`]): a window of a process above our integrity level goes to the helper when the
//! helper is connected and current ([`route`]); everything else, and every case where the helper is off, missing or failing,
//! takes today's path (Windows' refusal) plus one `info` line naming the window as elevated. The calls to the helper are
//! queued to a worker thread ([`worker`]): the UI thread never waits on the pipe.

mod elevation;
mod route;
mod state;
mod worker;

use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, GetForegroundWindow};

use super::Hwnd;
pub use state::HelperState;
pub use worker::{environment_changed, sync};
use worker::{post, restart_on_demand, Job};

/// What an activation hands over (the facts [`super::focus::plan`] decided).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Activation {
    /// The window the user chose.
    pub hwnd: Hwnd,
    /// The window that gets the foreground (its modal dialog, else the window).
    pub foreground_to: Hwnd,
    /// The window is minimised: restore it after the raise.
    pub restore: bool,
    /// `AllowSetForegroundWindow` for the helper first (the entitling input is still the last one).
    pub grant: bool,
    /// The helper may join other threads' input state for the call (the same rule as the normal raise).
    pub attach: bool,
}

/// Whether `h` belongs to a process above our integrity level, and which process.
fn elevated_pid(h: Hwnd) -> Option<u32> {
    let pid = elevation::pid_of(h);
    elevation::is_elevated(pid).then_some(pid)
}

/// The one `info` line of a window that stays on the normal path although it is elevated.
fn note_refused(what: &str, h: Hwnd, pid: u32) {
    log::info!(
        "{what} {h:#x}: window of an elevated process (pid {pid}); admin helper {}: Windows will refuse it (switch on \"Control admin windows\" in the settings)",
        state::state().label()
    );
}

fn allow_helper() {
    let pid = state::helper_pid();
    if pid == 0 {
        return;
    }
    // SAFETY: a plain call; a refusal only leaves the helper to the normal foreground rules.
    if let Err(e) = unsafe { AllowSetForegroundWindow(pid) } {
        log::debug!("AllowSetForegroundWindow({pid}) for the admin helper: {e}");
    }
}

/// The foreground window now (`0`: none).
fn foreground() -> Hwnd {
    // SAFETY: a plain call.
    unsafe { GetForegroundWindow() }.0 as isize
}

/// Hands an activation of an elevated window to the helper. `Some(detail)` when it was queued (the helper's answer is logged
/// when it comes); `None` for a normal window, or when the helper cannot take it (the caller takes the normal path; an
/// elevated window then gets one `info` line).
pub fn activate(a: &Activation) -> Option<String> {
    let pid = elevated_pid(a.hwnd)?;
    if route::route(true, state::state()) == route::Route::Normal {
        note_refused("activate", a.hwnd, pid);
        restart_on_demand();
        return None;
    }
    if a.grant {
        allow_helper();
    }
    // The fullscreen rules are read only when the helper may join a thread at all, on one foreground window that goes in
    // the request: the helper joins only while that window still is in front (a game may have come up since).
    let (front, front_fs, target_fs) = if a.attach {
        let front = foreground();
        (
            front,
            front != 0 && crate::fullscreen::is_fullscreen_app(front),
            crate::fullscreen::is_fullscreen_target(a.hwnd),
        )
    } else {
        (0, false, false)
    };
    let flags = route::join_flags(a.attach, front, front_fs, target_fs);
    let job = Job::Activate {
        hwnd: a.foreground_to as i64,
        flags,
        front: route::front_for_request(flags, front),
        restore: a.restore.then_some(a.hwnd as i64),
    };
    if !post(job) {
        note_refused("activate", a.hwnd, pid);
        return None;
    }
    Some(format!(
        "handed to the admin helper (window of elevated pid {pid}; join front {}, target {})",
        flags.join_front, flags.join_target
    ))
}

/// Hands a minimise of an elevated window to the helper. `true` when it was queued; `false` for a normal window or when the
/// helper cannot take it (the caller's own `ShowWindowAsync` then runs, and an elevated window gets one `info` line).
pub fn minimize(h: Hwnd) -> bool {
    let Some(pid) = elevated_pid(h) else {
        return false;
    };
    if route::route(true, state::state()) == route::Route::Normal {
        note_refused("minimise", h, pid);
        restart_on_demand();
        return false;
    }
    if post(Job::Minimize { hwnd: h as i64 }) {
        true
    } else {
        note_refused("minimise", h, pid);
        false
    }
}

#[cfg(test)]
mod tests;
