//! What an app did after a click, written to the log a moment later: which windows its process has, where they are, and who has
//! the foreground. An app that shows no menu either made no window, made one that is not visible or is off the screen, or lost
//! the foreground at once; this says which. One shot per click, on its own thread (never the UI's).

use std::time::Duration;

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, GWL_EXSTYLE, WS_EX_NOACTIVATE,
    WS_EX_TOPMOST,
};

/// How long after the click the windows are looked at (the app's menu opens within a few frames).
const AFTER: Duration = Duration::from_millis(400);
/// Windows named in the line at most (a browser has dozens).
const MAX_WINDOWS: usize = 12;

/// One top-level window of the app's process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Window {
    pub class: String,
    pub rect: (i32, i32, i32, i32),
    pub visible: bool,
    pub ex_style: u32,
}

/// `"Class" (l, t, r, b) visible topmost`, one window for the log.
pub(super) fn describe_window(w: &Window) -> String {
    format!(
        "{:?} ({}, {}, {}, {}) {}{}{}",
        w.class,
        w.rect.0,
        w.rect.1,
        w.rect.2,
        w.rect.3,
        if w.visible { "visible" } else { "hidden" },
        if w.ex_style & WS_EX_TOPMOST.0 != 0 {
            " topmost"
        } else {
            ""
        },
        if w.ex_style & WS_EX_NOACTIVATE.0 != 0 {
            " noactivate"
        } else {
            ""
        }
    )
}

/// The visible windows first (a menu is one), at most [`MAX_WINDOWS`], and how many were left out.
pub(super) fn describe_windows(mut windows: Vec<Window>) -> String {
    windows.sort_by_key(|w| !w.visible);
    let more = windows.len().saturating_sub(MAX_WINDOWS);
    let mut parts: Vec<String> = windows
        .iter()
        .take(MAX_WINDOWS)
        .map(describe_window)
        .collect();
    if more > 0 {
        parts.push(format!("and {more} more"));
    }
    if parts.is_empty() {
        "no window".into()
    } else {
        parts.join("; ")
    }
}

struct Args {
    pid: u32,
    found: Vec<Window>,
}

fn class_of(h: HWND) -> String {
    let mut class = [0u16; 128];
    // SAFETY: `class` is a live buffer; any handle value is accepted.
    let n = unsafe { GetClassNameW(h, &mut class) };
    String::from_utf16_lossy(&class[..n.max(0) as usize])
}

unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
    // SAFETY: `lp` is the address of the `Args` that `windows_of` keeps alive for the whole enumeration.
    let args = unsafe { &mut *(lp.0 as *mut Args) };
    let mut pid = 0u32;
    // SAFETY: plain calls on a handle the system just gave; `pid` and `rect` are live locals.
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == args.pid {
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            args.found.push(Window {
                class: class_of(h),
                rect: (r.left, r.top, r.right, r.bottom),
                visible: IsWindowVisible(h).as_bool(),
                ex_style: GetWindowLongPtrW(h, GWL_EXSTYLE) as u32,
            });
        }
    }
    BOOL(1)
}

/// The top-level windows of process `pid`.
fn windows_of(pid: u32) -> Vec<Window> {
    let mut args = Args {
        pid,
        found: Vec::new(),
    };
    // SAFETY: `args` outlives the call, and the callback only reads and fills it.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut args as *mut Args as isize)) };
    args.found
}

/// Who has the foreground now: `pid 1234 "Class" (the app's)`, or `(not the app's)` when it is not process `app`.
fn foreground(app: u32) -> String {
    // SAFETY: plain calls; `pid` is a live local.
    unsafe {
        let h = GetForegroundWindow();
        if h.0.is_null() {
            return "none".into();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        format!(
            "pid {pid} {:?} ({})",
            class_of(h),
            if pid == app {
                "the app's"
            } else {
                "not the app's"
            }
        )
    }
}

/// Writes the probe line `AFTER` the click on an icon of process `pid`.
pub(super) fn later(pid: u32) {
    if pid == 0 {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("tray-probe".into())
        .spawn(move || {
            std::thread::sleep(AFTER);
            let mut cursor = POINT::default();
            // SAFETY: `cursor` is a live local.
            let _ = unsafe { GetCursorPos(&mut cursor) };
            log::info!(
                "tray click probe {} ms later: pid {pid} has {}; foreground {}; pointer ({}, {})",
                AFTER.as_millis(),
                describe_windows(windows_of(pid)),
                foreground(pid),
                cursor.x,
                cursor.y
            );
        });
    if let Err(e) = spawned {
        log::debug!("tray click probe: no thread ({e})");
    }
}

#[cfg(test)]
mod tests;
