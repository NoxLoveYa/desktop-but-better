//! What the three commands do to a window (docs/window-switching.md 2.8). The helper runs at high integrity, so User
//! Interface Privilege Isolation lets it call these on the windows of administrator programs, which dbb-shell cannot.
//!
//! Every command first checks that the handle is a visible top-level window ([`usable`]). An activation **never makes a
//! plain `SetForegroundWindow`**: this process is not the foreground process and holds no right, so Windows would refuse it
//! and flash the target's taskbar button (which reveals the hidden Windows taskbar). The first call is the one made while
//! attached to another thread, which is what gets the foreground (docs/window-switching.md 2.5): the thread of the
//! foreground window, then the target's, as far as the request allows ([`decide`]; never a hung thread; dbb-shell leaves out
//! a fullscreen app's thread), each checked with `GetForegroundWindow`. When no join is possible and nothing fullscreen can be
//! covered, the window is only put on top of the z-order, without activation. Minimise and restore only queue
//! (`ShowWindowAsync`), so a hung window cannot stall the helper. No synthetic input, no Alt.

use windows::Win32::{
    Foundation::HWND,
    System::Threading::{AttachThreadInput, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::IsWindowEnabled,
        WindowsAndMessaging::{
            BringWindowToTop, GetAncestor, GetForegroundWindow, GetLastActivePopup,
            GetWindowLongPtrW, GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindow,
            IsWindowVisible, SetForegroundWindow, SetWindowPos, ShowWindowAsync, GA_ROOT,
            GWL_EXSTYLE, HWND_TOP, HWND_TOPMOST, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOOWNERZORDER, SWP_NOSIZE, SW_MINIMIZE, SW_RESTORE, WS_EX_TOPMOST,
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

/// `SetForegroundWindow`, checked with `GetForegroundWindow` (it reports success for some refusals). Only called while this
/// thread is attached to another one ([`attached_set`]): a plain call would be refused and flash the taskbar.
fn set_foreground(w: HWND) -> bool {
    // SAFETY: a plain call with a handle by value.
    let _ = unsafe { SetForegroundWindow(w) };
    is_foreground(w)
}

/// One attached `SetForegroundWindow`: this thread joins `other` for the call and leaves again, whatever the result.
/// `to_top`: `BringWindowToTop` first (not when a fullscreen app is in front: it could cover it).
fn attached_set(w: HWND, other: u32, to_top: bool) -> Result<bool, ()> {
    // SAFETY: plain calls; the attachment is undone before returning.
    unsafe {
        let ours = GetCurrentThreadId();
        if !AttachThreadInput(ours, other, true).as_bool() {
            return Err(());
        }
        if to_top {
            let _ = BringWindowToTop(w);
        }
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

/// Whether the foreground window is still `expected`, the one the joins were judged on. `Err` with the reason for the reply.
/// Pure.
pub fn front_unchanged(expected: i64, now: i64) -> Result<(), String> {
    if expected == now {
        Ok(())
    } else {
        Err(format!(
            "the foreground window changed ({expected:#x}, now {now:#x})"
        ))
    }
}

/// What an activation does, decided before any window call from the request and the foreground window read on entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    /// The joins that may be tried (a subset of the request's flags).
    pub flags: Flags,
    /// When no join took the foreground: put the window on top of the z-order, without activation.
    pub raise: bool,
    /// The front window is the fullscreen app dbb-shell judged (a front window named while no front join is allowed): no
    /// `BringWindowToTop` and no raise over it.
    pub front_fullscreen: bool,
    /// The foreground window the joins are judged on (checked again right before each join).
    pub judged_on: i64,
    /// Why the request was cut down (`None`: it stands).
    pub note: Option<&'static str>,
}

/// Pure. `front`: the foreground window dbb-shell judged the fullscreen rules on (`0`: none; the request names it only when a
/// join is allowed). `now`: `GetForegroundWindow()` on entry, before any call of ours. There is no plain
/// `SetForegroundWindow` in any case: it would be refused and flash the taskbar.
///
/// - no join allowed (a fullscreen app in front and as the target, or other input since the click): nothing is called;
/// - the foreground is still `front`: the joins stand; the z-order raise only when that window is not a fullscreen app (a
///   front window named while no front join is allowed is the fullscreen one dbb-shell judged);
/// - the foreground is NULL while `front` was a window (a window losing activation, or none): no front thread to join, so
///   only the target's, and the same raise rule: nothing is in front that a fullscreen rule could be about;
/// - another window now: it may be a fullscreen app dbb-shell never judged, so nothing is joined or raised.
pub fn decide(flags: Flags, front: i64, now: i64) -> Decision {
    let front_fullscreen = front != 0 && !flags.join_front;
    let mut d = Decision {
        flags,
        raise: !front_fullscreen,
        front_fullscreen,
        judged_on: now,
        note: None,
    };
    if !flags.join_front && !flags.join_target {
        d.raise = false;
        d.note =
            Some("no join allowed (fullscreen or other input since the click): nothing called");
    } else if now == 0 && front != 0 {
        d.flags.join_front = false;
        d.note = Some("foreground is NULL here: front thread not joined");
    } else if now != front {
        d.flags = Flags::default();
        d.raise = false;
        d.note = Some("the foreground window changed: nothing joined or raised");
    }
    d
}

/// Whether the z-order raise goes to `HWND_TOPMOST` (a topmost window stays topmost, a normal one stays normal). Pure.
pub fn topmost(ex_style: u32) -> bool {
    ex_style & WS_EX_TOPMOST.0 != 0
}

/// Puts `w` on top of the z-order without activating it. Asynchronous: it does not wait on a hung window.
fn raise_without_activation(w: HWND) -> bool {
    // SAFETY: a plain read, then an asynchronous call on a handle checked as usable; a stale handle fails.
    unsafe {
        let after = if topmost(GetWindowLongPtrW(w, GWL_EXSTYLE) as u32) {
            HWND_TOPMOST
        } else {
            HWND_TOP
        };
        SetWindowPos(
            w,
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
        )
    }
    .is_ok()
}

/// The joins in order, each checked right before it. `Ok(detail)`: one took the foreground; `Err(detail)`: none did.
fn try_joins(target: HWND, front: i64, d: &Decision, mut detail: String) -> Result<String, String> {
    let front_window = window(front);
    // SAFETY: a plain call.
    let ours = unsafe { GetCurrentThreadId() };
    for (what, thread) in joins(
        d.flags,
        ours,
        (thread_of(front_window), hung(front_window)),
        (thread_of(target), hung(target)),
    ) {
        // Checked right before each join: a join of a thread needs the situation it was judged in.
        // SAFETY: a plain call.
        let now = number(unsafe { GetForegroundWindow() });
        if let Err(why) = front_unchanged(d.judged_on, now) {
            detail.push_str(&format!("; {what} thread {thread}: not joined, {why}"));
            return Err(detail);
        }
        match attached_set(target, thread, !d.front_fullscreen) {
            Ok(true) => return Ok(format!("{detail}; attach {what} thread {thread}: taken")),
            Ok(false) => detail.push_str(&format!("; attach {what} thread {thread}: refused")),
            Err(()) => detail.push_str(&format!("; attach {what} thread {thread}: not attached")),
        }
    }
    Err(detail)
}

fn activate(hwnd: i64, flags: Flags, front: i64) -> Reply {
    let w = window(hwnd);
    if !usable(w) {
        return Reply::new(Status::NotUsable, "not a visible top-level window");
    }
    let target = foreground_target(w);
    // Read before any call of ours, so the log tells a foreground that was NULL already from one our calls changed.
    // SAFETY: a plain call.
    let now = number(unsafe { GetForegroundWindow() });
    let d = decide(flags, front, now);
    let mut detail = format!("no plain call; foreground on entry {now:#x}");
    if let Some(note) = d.note {
        detail.push_str(&format!("; {note}"));
    }
    match try_joins(target, front, &d, detail) {
        Ok(detail) => Reply::new(Status::Ok, detail),
        Err(mut detail) => {
            if d.raise {
                let done = raise_without_activation(target);
                detail.push_str(&format!(
                    "; z-order raise without activation: {}",
                    if done { "queued" } else { "refused" }
                ));
            }
            Reply::new(Status::Refused, detail)
        }
    }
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
