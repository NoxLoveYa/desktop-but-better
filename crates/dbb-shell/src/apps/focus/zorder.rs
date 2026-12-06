//! The last step of an activation that was refused to the end (docs/window-switching.md 2.5 step 6): bring the window to
//! the top of the z-order **without activating it**. It then shows on its own monitor above the other normal windows
//! there, and whatever has the keyboard (a fullscreen game on another monitor) keeps it. Nothing here can minimise or
//! deactivate another window, because nothing here activates.
//!
//! The order of a refused activation: the plain raise, the attach to the target's thread (the thread of a fullscreen app
//! is never joined, in front or as the target), the one retry ([`super::retry`]) where the caller asks for it, then this,
//! which is skipped when it would cover a fullscreen app that is in front on the target's monitor ([`fallback`]).

use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST},
    UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowLongPtrW, SetWindowPos, ShowWindowAsync, GWL_EXSTYLE,
        HWND_TOP, HWND_TOPMOST, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER,
        SWP_NOSIZE, SW_SHOWNOACTIVATE, WS_EX_TOPMOST,
    },
};

use super::{hwnd, retry, Way};
use crate::apps::Hwnd;

/// What follows the first raise of an activation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Nothing more: it worked, or the user's input moved on (Windows is left to flash the button).
    Done,
    /// The caller asked for the one retry, which ends in [`Next::ZOrder`] when it fails too.
    Retry,
    /// Raise without activating, now.
    ZOrder,
}

/// What an activation does after its first raise went `way`. `retry_wanted`: the caller asks for the retry. `entitled`:
/// the input that entitles us is still the last one (the click, or a held foreground).
pub fn after_first_raise(way: Way, retry_wanted: bool, entitled: bool) -> Next {
    let failed = way == Way::Failed;
    if retry::schedules(failed, retry_wanted, false) {
        Next::Retry
    } else if failed && entitled {
        Next::ZOrder
    } else {
        Next::Done
    }
}

/// Where in the z-order the window goes: a topmost window stays topmost, a normal one stays normal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Insert {
    Top,
    Topmost,
}

/// What [`raise`] does to a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    /// Restore it first, without activating (it is minimised).
    pub restore: bool,
    pub insert: Insert,
}

/// Pure decision of [`raise`], from `IsIconic` and the extended style of the window.
pub fn plan(minimized: bool, ex_style: u32) -> Plan {
    Plan {
        restore: minimized,
        insert: if ex_style & WS_EX_TOPMOST.0 != 0 {
            Insert::Topmost
        } else {
            Insert::Top
        },
    }
}

/// What a [`raise`] asked of one window, for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Done {
    pub plan: Plan,
    /// `ShowWindowAsync` queued the restore (only when it was needed).
    pub restored: Option<bool>,
    /// `SetWindowPos` was queued (it is asynchronous, so the placement itself is not known).
    pub placed: bool,
}

impl Done {
    /// One short phrase for the activation's log line.
    pub fn describe(&self) -> String {
        let restore = match self.restored {
            None => String::new(),
            Some(ok) => format!(
                ", restored without activation: {}",
                if ok { "queued" } else { "refused" }
            ),
        };
        format!(
            "z-order raise without activation ({:?}{restore}): {}",
            self.plan.insert,
            if self.placed { "queued" } else { "refused" }
        )
    }
}

/// The last step of a refused activation: [`raise`] the window, unless that would cover a fullscreen app that is in front on
/// the same monitor (a game keeps its screen; Windows is left to flash the button). `(Way::Raised, what was done)`, or
/// `(Way::Failed, why nothing was)`.
pub fn fallback(target: Hwnd, foreground_to: Hwnd, minimized: bool) -> (Way, String) {
    if over_fullscreen_front(hwnd(target)) {
        return (
            Way::Failed,
            "z-order raise skipped: it would cover the fullscreen app in front on this monitor"
                .into(),
        );
    }
    (
        Way::Raised,
        describe(&raise(target, foreground_to, minimized)),
    )
}

/// A fullscreen app is the foreground window and `target` is on its monitor.
fn over_fullscreen_front(target: HWND) -> bool {
    // SAFETY: a plain call.
    let front = unsafe { GetForegroundWindow() };
    if front.0.is_null() || !crate::fullscreen::is_fullscreen_app(front.0 as isize) {
        return false;
    }
    // SAFETY: plain calls; a stale handle answers the nearest monitor.
    let (front_monitor, target_monitor) = unsafe {
        (
            MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST).0 as isize,
            MonitorFromWindow(target, MONITOR_DEFAULTTONEAREST).0 as isize,
        )
    };
    crate::glass_window::covers_fullscreen_front(true, front_monitor, target_monitor)
}

/// Brings `windows` (the target, and its modal dialog when that is what gets the foreground) to the top of the z-order of
/// their monitor, never activating one. `minimized`: the target is minimised, so it is restored first with
/// `SW_SHOWNOACTIVATE`. Both calls are asynchronous: neither waits for a hung window.
fn raise(target: Hwnd, foreground_to: Hwnd, minimized: bool) -> Vec<Done> {
    let mut windows = vec![target];
    if foreground_to != target {
        windows.push(foreground_to);
    }
    windows
        .into_iter()
        .map(|h| raise_one(hwnd(h), minimized && h == target))
        .collect()
}

fn raise_one(w: HWND, minimized: bool) -> Done {
    // SAFETY: a plain read on a handle that may be stale (it then answers 0).
    let ex_style = unsafe { GetWindowLongPtrW(w, GWL_EXSTYLE) } as u32;
    let plan = plan(minimized, ex_style);
    // SAFETY: asynchronous calls on a handle that may be stale; they fail then. Restore first, so the window is on the
    // screen when it is put on top.
    let restored = plan
        .restore
        .then(|| unsafe { ShowWindowAsync(w, SW_SHOWNOACTIVATE) }.as_bool());
    let after = match plan.insert {
        Insert::Top => HWND_TOP,
        Insert::Topmost => HWND_TOPMOST,
    };
    // SAFETY: as above; no move, no resize, no activation, and the window's owner-ownee order is left alone.
    let placed = unsafe {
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
    .is_ok();
    Done {
        plan,
        restored,
        placed,
    }
}

/// The log phrase of a whole [`raise`].
pub fn describe(done: &[Done]) -> String {
    done.iter()
        .map(Done::describe)
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests;
