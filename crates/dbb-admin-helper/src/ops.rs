//! What the two commands do to a window (docs/window-switching.md 2.8). The helper runs at high integrity, so User Interface
//! Privilege Isolation lets it call these on the windows of administrator programs, which dbb-shell cannot.
//!
//! Every command first checks that the handle is a visible top-level window ([`usable`]). An activation is the ladder of
//! `dbb-activate` (docs/window-switching.md 2.5), the same code dbb-shell runs, without its plain call: this process is not
//! the foreground process and holds no right, so Windows would refuse the call and flash the target's taskbar button, which
//! reveals the hidden Windows taskbar. So the order here is the restore of a minimised window, the attach to the foreground
//! window's thread (a fullscreen game's too), the injected Alt tap (Alt, an unassigned key, tagged for dbb-shell's hook) with
//! a plain call after it, and, when all of that failed, the z-order raise without activation. With `escalate` off (the user
//! gave other input since the click; dbb-shell re-checks it right before the call) only a restore without activation
//! (`SW_SHOWNOACTIVATE`) is made: `SW_RESTORE` would activate, and a refusal flashes the taskbar button. With `restored`
//! (dbb-shell already queued the restore) none is made, since a second `SW_RESTORE` would un-maximise the window. The
//! restore, the minimise and the raise only queue (`ShowWindowAsync`, `SetWindowPos` with `SWP_ASYNCWINDOWPOS`), so a hung
//! window cannot stall the helper, and a hung thread is never joined.

use windows::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::IsWindowEnabled,
        WindowsAndMessaging::{
            GetAncestor, GetLastActivePopup, IsWindow, IsWindowVisible, ShowWindowAsync, GA_ROOT,
            SW_MINIMIZE,
        },
    },
};

use dbb_activate::{ladder, Report, Req, Way, WinOs};
use dbb_admin_helper::{
    protocol::{Command, Reply, Status},
    server::Handler,
};

/// The helper's handler: the real window calls.
pub struct Ops;

fn window(hwnd: i64) -> HWND {
    HWND(hwnd as isize as *mut _)
}

/// Whether `w` is a visible top-level window (not a child, not gone, not hidden).
fn usable(w: HWND) -> bool {
    // SAFETY: plain calls with a handle by value; a stale handle answers false or null.
    unsafe {
        IsWindow(Some(w)).as_bool() && IsWindowVisible(w).as_bool() && GetAncestor(w, GA_ROOT) == w
    }
}

/// The window that gets the foreground: the last active popup of `w` when it is visible and enabled (a modal dialog), else `w`.
fn foreground_target(w: HWND) -> HWND {
    // SAFETY: plain calls with a handle by value.
    unsafe {
        let p = GetLastActivePopup(w);
        if p != w && !p.0.is_null() && IsWindowVisible(p).as_bool() && IsWindowEnabled(p).as_bool()
        {
            p
        } else {
            w
        }
    }
}

/// The reply status of an activation that ended `way`: done when the window has the foreground, refused otherwise (a window
/// that was only raised without activation is not in front). Pure.
pub fn status_of(way: Way) -> Status {
    if way.took_foreground() {
        Status::Ok
    } else {
        Status::Refused
    }
}

/// The ladder's request for an activation of `hwnd` whose foreground window is `target`: no plain call (see the module
/// doc), the z-order raise as the last resort, and the steps beyond the restore (and the activating `SW_RESTORE` itself) only
/// with `escalate`. `restored`: dbb-shell already queued the restore, so the ladder restores nothing. Pure.
pub fn request(hwnd: i64, target: i64, escalate: bool, restored: bool) -> Req {
    Req {
        hwnd: hwnd as isize,
        restore: !restored,
        foreground_to: target as isize,
        plain: false,
        entitled: escalate,
        z_order: escalate,
        waits: ladder::WAIT_TICKS,
    }
}

/// The reply of a finished ladder: the status, and the steps for dbb-shell's log.
pub fn reply_of(report: &Report) -> Reply {
    Reply::new(status_of(report.way), report.describe())
}

fn activate(hwnd: i64, escalate: bool, restored: bool) -> Reply {
    let w = window(hwnd);
    if !usable(w) {
        return Reply::new(Status::NotUsable, "not a visible top-level window");
    }
    let target = foreground_target(w).0 as isize as i64;
    let report = ladder::run(
        &mut WinOs::new(),
        &request(hwnd, target, escalate, restored),
    );
    reply_of(&report)
}

fn minimize(hwnd: i64) -> Reply {
    let w = window(hwnd);
    if !usable(w) {
        return Reply::new(Status::NotUsable, "not a visible top-level window");
    }
    // SAFETY: an asynchronous call on a handle checked just above.
    if unsafe { ShowWindowAsync(w, SW_MINIMIZE) }.as_bool() {
        Reply::new(Status::Ok, "minimise queued")
    } else {
        Reply::new(Status::Refused, "minimise refused")
    }
}

impl Handler for Ops {
    fn handle(&mut self, command: Command) -> Reply {
        match command {
            Command::Activate {
                hwnd,
                escalate,
                restored,
            } => activate(hwnd, escalate, restored),
            Command::Minimize { hwnd } => minimize(hwnd),
        }
    }
}

#[cfg(test)]
mod tests;
