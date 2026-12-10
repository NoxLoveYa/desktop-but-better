//! Windows of elevated (administrator) programs (docs/window-switching.md 2.8).
//!
//! Why they need their own path: User Interface Privilege Isolation stops a medium-integrity program from sending window
//! messages to, attaching its input to, or (in practice) activating a window of a higher-integrity program, so the shell's own
//! calls on Task Manager are refused (`ShowWindowAsync` and `AttachThreadInput` fail; the plain `SetForegroundWindow` is
//! refused, and the injected keys of the ladder are dropped). The opt-in helper (`dbb-admin-helper`, started elevated by a
//! Task Scheduler task, only while `apps.admin_windows` is on) runs the same ladder (`dbb-activate`) from a high-integrity
//! process.
//!
//! The shell decides per window ([`elevation`]): a window of a process above our integrity level goes to the helper when the
//! helper is connected and current ([`route`]); everything else, and every case where the helper is off, missing or failing,
//! takes the shell's own ladder, as far as Windows allows it, plus one `info` line naming the window as elevated. The calls to the helper are
//! queued to a worker thread ([`worker`]): the UI thread never waits on the pipe. An outdated helper is reinstalled by the
//! shell itself at its start ([`update`]).

mod elevation;
mod route;
mod state;
mod update;
mod worker;

use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, GetForegroundWindow};

use super::Hwnd;
pub use route::Elevated;
pub use state::HelperState;
pub use update::{fullscreen_changed, start as start_update};
pub use worker::{environment_changed, sync};
use worker::{post, restart_on_demand, Job};

/// What an activation hands over (the facts [`super::focus::plan`] decided).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Activation {
    /// The window the user chose. The helper restores it when it is minimised and finds its modal dialog itself.
    pub hwnd: Hwnd,
    /// `AllowSetForegroundWindow` for the helper first (the entitling input is still the last one).
    pub grant: bool,
    /// The helper may go beyond the restore (the attach, the keys, the z-order raise: the same rule as the normal ladder).
    pub escalate: bool,
    /// The shell already queued the restore of `hwnd` (its first half ran before the hand-over): the helper restores
    /// nothing, since a second `SW_RESTORE` would un-maximise the window.
    pub restored: bool,
    /// The tick the user's other input is measured from ([`super::focus::Entitlement::anchor`]). The worker asks again
    /// right before the call to the helper, which may be a while after the click, and clears `escalate` when the user
    /// typed or clicked since.
    pub anchor: u32,
    /// The activation's number (`Some` when entitled): the worker drops the job when a newer activation has started
    /// since, so the helper never pulls a window up behind the newer one.
    pub number: Option<u64>,
}

/// Whether `h` belongs to a process above our integrity level, and which process.
fn elevated_pid(h: Hwnd) -> Option<u32> {
    let pid = elevation::pid_of(h);
    elevation::is_elevated(pid).then_some(pid)
}

/// Whether the window `h` itself belongs to a process above our integrity level (the foreground window is not asked,
/// unlike [`party_of`]). The launcher's window rows say "Administrator" for these.
pub fn is_elevated_window(h: Hwnd) -> bool {
    elevated_pid(h).is_some()
}

/// The one `info` line of a window that stays on the normal path although it is elevated.
fn note_refused(what: &str, h: Hwnd, who: &str, pid: u32) {
    log::info!(
        "{what} {h:#x}: {who} of an elevated process (pid {pid}); admin helper {}: Windows will refuse what it can (switch on \"Control admin windows\" in the settings)",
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

/// The elevated party of an activation of `h`: the window itself, else the foreground window (a protected game, whose
/// process cannot even be opened for a read, counts as elevated). `None` for an activation of normal windows, which never
/// goes near the helper.
pub fn party_of(h: Hwnd) -> Option<Elevated> {
    let front = foreground();
    route::elevated_party(
        elevated_pid(h),
        (front != 0).then(|| elevated_pid(front)).flatten(),
    )
}

/// The worker's job for an activation. Pure.
fn job_of(a: &Activation) -> Job {
    Job::Activate {
        hwnd: a.hwnd as i64,
        escalate: a.escalate,
        restored: a.restored,
        anchor: a.anchor,
        number: a.number,
    }
}

/// Hands an activation to the helper. `Some(detail)` when it was queued (the helper's answer is logged when it comes);
/// `None` when the helper cannot take it (the caller runs the ladder itself, as far as Windows allows; the elevated party
/// then gets one `info` line). The caller asks for a hand-over only when it is needed: at once for an elevated target, and
/// for an elevated window only in front after the shell's own plain call was refused, so nothing is logged when that call
/// worked.
pub fn hand_over(a: &Activation, party: Elevated) -> Option<String> {
    let (who, pid) = match party {
        Elevated::Target(pid) => ("window", pid),
        Elevated::Front(pid) => ("foreground window", pid),
    };
    if route::route(true, state::state()) == route::Route::Normal {
        note_refused("activate", a.hwnd, who, pid);
        restart_on_demand();
        return None;
    }
    if a.grant {
        allow_helper();
    }
    if !post(job_of(a)) {
        note_refused("activate", a.hwnd, who, pid);
        return None;
    }
    Some(format!(
        "handed to the admin helper ({who} of elevated pid {pid}; steps beyond the restore: {})",
        if a.escalate { "allowed" } else { "not allowed" }
    ))
}

/// Hands a minimise of an elevated window to the helper. `true` when it was queued; `false` for a normal window or when the
/// helper cannot take it (the caller's own `ShowWindowAsync` then runs, and an elevated window gets one `info` line).
pub fn minimize(h: Hwnd) -> bool {
    let Some(pid) = elevated_pid(h) else {
        return false;
    };
    if route::route(true, state::state()) == route::Route::Normal {
        note_refused("minimise", h, "window", pid);
        restart_on_demand();
        return false;
    }
    if post(Job::Minimize { hwnd: h as i64 }) {
        true
    } else {
        note_refused("minimise", h, "window", pid);
        false
    }
}

#[cfg(test)]
mod tests;
