//! What the three commands do to a window (docs/window-switching.md 2.8). The helper runs at high integrity, so User
//! Interface Privilege Isolation lets it call these on the windows of administrator programs, which dbb-shell cannot.
//!
//! Every command first checks that the handle is a visible top-level window ([`usable`]). Activation follows the order of
//! docs/window-switching.md 2.5: the plain `SetForegroundWindow` (dbb-shell called `AllowSetForegroundWindow` for this
//! process just before), then the attaches the request allows (the thread of the foreground window, then the target's;
//! never a hung thread; dbb-shell leaves out a fullscreen app's thread), each checked with `GetForegroundWindow`. Minimise
//! and restore only queue (`ShowWindowAsync`), so a hung window cannot stall the helper. No synthetic input, no Alt.

use windows::Win32::{
    Foundation::HWND,
    System::Threading::{AttachThreadInput, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::IsWindowEnabled,
        WindowsAndMessaging::{
            BringWindowToTop, GetAncestor, GetForegroundWindow, GetLastActivePopup,
            GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindow, IsWindowVisible,
            SetForegroundWindow, ShowWindowAsync, GA_ROOT, SW_MINIMIZE, SW_RESTORE,
        },
    },
};

use dbb_admin_helper::{
    protocol::{Command, Flags, Reply, Status},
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

fn thread_of(w: HWND) -> u32 {
    if w.0.is_null() {
        return 0;
    }
    // SAFETY: a plain call.
    unsafe { GetWindowThreadProcessId(w, None) }
}

fn hung(w: HWND) -> bool {
    // SAFETY: a plain call that does not wait on the window.
    !w.0.is_null() && unsafe { IsHungAppWindow(w) }.as_bool()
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

fn is_foreground(w: HWND) -> bool {
    // SAFETY: a plain call.
    unsafe { GetForegroundWindow() == w }
}

/// `SetForegroundWindow`, checked with `GetForegroundWindow` (it reports success for some refusals).
fn set_foreground(w: HWND) -> bool {
    // SAFETY: a plain call with a handle by value.
    let _ = unsafe { SetForegroundWindow(w) };
    is_foreground(w)
}

/// One attached `SetForegroundWindow`: this thread joins `other` for the call and leaves again, whatever the result.
fn attached_set(w: HWND, other: u32) -> Result<bool, ()> {
    // SAFETY: plain calls; the attachment is undone before returning.
    unsafe {
        let ours = GetCurrentThreadId();
        if !AttachThreadInput(ours, other, true).as_bool() {
            return Err(());
        }
        let _ = BringWindowToTop(w);
        let taken = set_foreground(w);
        let _ = AttachThreadInput(ours, other, false);
        Ok(taken)
    }
}

/// The threads an activation may join, in order, from the foreground window, the target and what the request allows.
/// Pure: `ours` is this thread. The foreground thread first, then the target's; a hung thread, this thread, and a thread
/// listed already are left out.
pub fn joins(
    flags: Flags,
    ours: u32,
    front: (u32, bool),
    target: (u32, bool),
) -> Vec<(&'static str, u32)> {
    let mut v = Vec::with_capacity(2);
    if flags.join_front && front.0 != 0 && front.0 != ours && !front.1 {
        v.push(("front", front.0));
    }
    if flags.join_target && target.0 != 0 && target.0 != ours && target.0 != front.0 && !target.1 {
        v.push(("target", target.0));
    }
    v
}

/// The handle of `w` as the number the protocol carries.
fn number(w: HWND) -> i64 {
    w.0 as isize as i64
}

/// Whether the foreground window is still `expected`, the one dbb-shell judged the join flags on (the fullscreen rules are
/// its, decided on that window; a foreground window that changed since may be a fullscreen app it never judged). `Err` with
/// the reason for the reply. Pure.
pub fn front_unchanged(expected: i64, now: i64) -> Result<(), String> {
    if expected == now {
        Ok(())
    } else {
        Err(format!(
            "the foreground window changed ({expected:#x}, now {now:#x})"
        ))
    }
}

fn activate(hwnd: i64, flags: Flags, front: i64) -> Reply {
    let w = window(hwnd);
    if !usable(w) {
        return Reply::new(Status::NotUsable, "not a visible top-level window");
    }
    let target = foreground_target(w);
    if set_foreground(target) {
        return Reply::new(Status::Ok, "plain ok");
    }
    // The threads come from the window the flags were judged on, not from whatever is in front now.
    let front_window = window(front);
    // SAFETY: a plain call.
    let ours = unsafe { GetCurrentThreadId() };
    let mut detail = String::from("plain refused");
    for (what, thread) in joins(
        flags,
        ours,
        (thread_of(front_window), hung(front_window)),
        (thread_of(target), hung(target)),
    ) {
        // Checked right before each join: a join of a thread needs the situation the flags were judged in.
        // SAFETY: a plain call.
        let now = number(unsafe { GetForegroundWindow() });
        if let Err(why) = front_unchanged(front, now) {
            detail.push_str(&format!(
                "; attach {what} thread {thread}: not joined, {why}"
            ));
            break;
        }
        match attached_set(target, thread) {
            Ok(true) => {
                return Reply::new(
                    Status::Ok,
                    format!("{detail}; attach {what} thread {thread}: taken"),
                )
            }
            Ok(false) => detail.push_str(&format!("; attach {what} thread {thread}: refused")),
            Err(()) => detail.push_str(&format!("; attach {what} thread {thread}: not attached")),
        }
    }
    Reply::new(Status::Refused, detail)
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

fn restore(hwnd: i64) -> Reply {
    let w = window(hwnd);
    if !usable(w) {
        return Reply::new(Status::NotUsable, "not a visible top-level window");
    }
    // SAFETY: a plain call.
    if !unsafe { IsIconic(w) }.as_bool() {
        // `SW_RESTORE` would un-maximise a window that is not minimised.
        return Reply::new(Status::Ok, "not minimised: left alone");
    }
    // SAFETY: an asynchronous call on a handle checked above.
    if unsafe { ShowWindowAsync(w, SW_RESTORE) }.as_bool() {
        Reply::new(Status::Ok, "restore queued")
    } else {
        Reply::new(Status::Refused, "restore refused")
    }
}

impl Handler for Ops {
    fn handle(&mut self, command: Command) -> Reply {
        match command {
            Command::Activate { hwnd, flags, front } => activate(hwnd, flags, front),
            Command::Minimize { hwnd } => minimize(hwnd),
            Command::Restore { hwnd } => restore(hwnd),
        }
    }
}

#[cfg(test)]
mod tests;
