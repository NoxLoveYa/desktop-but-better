//! Window helpers and taskbar discovery (docs/taskbar-hide-restore.md 5.1). Read-only.
//!
//! Inside `crate::os` the module name `windows` shadows the crate: the crate is written `::windows`.

use super::super::{Rect, TaskbarInfo};
use crate::reveal;
use ::windows::core::{PCWSTR, PWSTR};
use ::windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use ::windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetAncestor, GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowRect,
    GetWindowTextW,
    GetWindowThreadProcessId, IsHungAppWindow, IsWindow, IsWindowVisible, GA_PARENT,
};
use std::ffi::c_void;

pub const PRIMARY_CLASS: &str = "Shell_TrayWnd";
pub const SECONDARY_CLASS: &str = "Shell_SecondaryTrayWnd";

/// More windows than this of one class is not a real desktop; stops a loop that never ends.
const MAX_PER_CLASS: usize = 64;

pub fn hwnd(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

pub fn raw(h: HWND) -> isize {
    h.0 as isize
}

pub fn is_window(h: isize) -> bool {
    // SAFETY: IsWindow accepts any handle value.
    unsafe { IsWindow(Some(hwnd(h))) }.as_bool()
}

pub fn is_visible(h: isize) -> bool {
    // SAFETY: IsWindowVisible accepts any handle value.
    unsafe { IsWindowVisible(hwnd(h)) }.as_bool()
}

pub fn is_hung(h: isize) -> bool {
    // SAFETY: IsHungAppWindow accepts any handle value and does not wait on the window.
    unsafe { IsHungAppWindow(hwnd(h)) }.as_bool()
}

pub fn class_name(h: isize) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: the buffer outlives the call; the length comes from the slice.
    let n = unsafe { GetClassNameW(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Stored caption. For a window of another process `GetWindowTextW` does not send `WM_GETTEXT`, so it cannot block
/// (5.1 step 3).
pub fn title(h: isize) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: the buffer outlives the call; the length comes from the slice.
    let n = unsafe { GetWindowTextW(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// `(pid, tid)`; `(0, 0)` for a dead window.
pub fn pid_tid(h: isize) -> (u32, u32) {
    let mut pid = 0u32;
    // SAFETY: `pid` outlives the call.
    let tid = unsafe { GetWindowThreadProcessId(hwnd(h), Some(&mut pid)) };
    (pid, tid)
}

pub fn rect(h: isize) -> Rect {
    let mut r = RECT::default();
    // SAFETY: `r` outlives the call. A failure leaves the zero rectangle.
    let _ = unsafe { GetWindowRect(hwnd(h), &mut r) };
    Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

pub fn shell_window() -> isize {
    // SAFETY: no arguments.
    raw(unsafe { GetShellWindow() })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Top-level windows of one class, in z-order, found with `FindWindowExW` (cheaper than `EnumWindows`).
fn find_all(class: &str) -> Vec<isize> {
    let class = wide(class);
    let mut found = Vec::new();
    let mut prev: Option<HWND> = None;
    while found.len() < MAX_PER_CLASS {
        // SAFETY: `class` is NUL-terminated and outlives the call.
        match unsafe { FindWindowExW(None, prev, PCWSTR(class.as_ptr()), PCWSTR::null()) } {
            Ok(h) if !h.0.is_null() => {
                found.push(raw(h));
                prev = Some(h);
            }
            _ => break,
        }
    }
    found
}

/// File name of the image of process `pid` (`explorer.exe`); `None` when the process cannot be queried.
fn image_file_name(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed below; the buffer outlives the call and `len` is its size in characters.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(process);
        if !ok {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit(['\\', '/']).next().map(str::to_owned)
    }
}

/// The image of process `pid` is `explorer.exe` (5.1 step 1, when there is no shell window).
fn is_explorer_process(pid: u32) -> bool {
    image_file_name(pid).is_some_and(|f| f.eq_ignore_ascii_case("explorer.exe"))
}

/// 3.6: is the window `h` part of the taskbar's surface (a taskbar, its tray flyouts, Start, search, the notification
/// and calendar flyouts)? Two cheap reads; the process image only for a UWP `CoreWindow`.
pub fn is_taskbar_surface(h: isize) -> bool {
    let class = class_name(h);
    let exe = if reveal::needs_exe(&class) { image_file_name(pid_tid(h).0).unwrap_or_default() } else { String::new() };
    reveal::is_taskbar_surface(&class, &exe)
}

/// 3.6: the foreground window is part of the taskbar's surface.
pub fn foreground_is_taskbar_surface() -> bool {
    // SAFETY: no arguments.
    let fg = raw(unsafe { GetForegroundWindow() });
    fg != 0 && is_taskbar_surface(fg)
}

fn eq_ascii(units: &[u16], s: &str) -> bool {
    units.len() == s.len() && units.iter().zip(s.bytes()).all(|(u, b)| *u == u16::from(b))
}

/// The WinEvent callback's test for a window it does not know (5.4 A steps 3 and 4): a taskbar class, a top-level
/// window with an empty title and, when `check_process`, owned by `explorer.exe`. No allocation, no blocking call:
/// the class goes into a stack buffer and the title read is the stored caption.
pub fn is_taskbar_candidate(h: isize, check_process: bool) -> bool {
    let mut class = [0u16; 32];
    // SAFETY: the buffer outlives the call; the length comes from the slice.
    let n = unsafe { GetClassNameW(hwnd(h), &mut class) };
    let class = &class[..n.max(0) as usize];
    if !(eq_ascii(class, PRIMARY_CLASS) || eq_ascii(class, SECONDARY_CLASS)) {
        return false;
    }
    // SAFETY: both calls accept any handle value.
    let top_level = unsafe { raw(GetAncestor(hwnd(h), GA_PARENT)) == raw(GetDesktopWindow()) };
    if !top_level {
        return false;
    }
    let mut title = [0u16; 2];
    // SAFETY: the buffer outlives the call; the length comes from the slice.
    if unsafe { GetWindowTextW(hwnd(h), &mut title) } != 0 {
        return false;
    }
    !check_process || is_explorer_process(pid_tid(h).0)
}

/// Result of one discovery pass.
pub struct Discovery {
    pub shell_hwnd: isize,
    pub shell_pid: Option<u32>,
    /// Every class match, with the verdict of the title and process filter. Primary taskbars come first.
    pub candidates: Vec<TaskbarInfo>,
}

/// The 5.1 rebuild: shell pid, then both classes, keep a window with an empty title owned by the shell process.
pub fn discover() -> Discovery {
    let shell_hwnd = shell_window();
    let mut shell_pid = (shell_hwnd != 0).then(|| pid_tid(shell_hwnd).0).filter(|p| *p != 0);

    let mut found: Vec<(isize, &str)> = find_all(PRIMARY_CLASS).into_iter().map(|h| (h, PRIMARY_CLASS)).collect();
    found.extend(find_all(SECONDARY_CLASS).into_iter().map(|h| (h, SECONDARY_CLASS)));

    if shell_pid.is_none() {
        // No desktop window (explorer starting or gone): trust the first primary taskbar if its image is explorer.
        shell_pid = found
            .iter()
            .find(|(_, c)| *c == PRIMARY_CLASS)
            .map(|(h, _)| pid_tid(*h).0)
            .filter(|pid| *pid != 0 && is_explorer_process(*pid));
    }

    let candidates = found
        .into_iter()
        .map(|(h, class)| {
            let (pid, tid) = pid_tid(h);
            let title = title(h);
            let rejected = if !title.is_empty() {
                Some("non-empty title")
            } else if Some(pid) != shell_pid {
                Some("not owned by the shell process")
            } else {
                None
            };
            TaskbarInfo {
                hwnd: h,
                class: class.to_owned(),
                title,
                pid,
                tid,
                visible: is_visible(h),
                rect: rect(h),
                rejected,
            }
        })
        .collect();
    Discovery { shell_hwnd, shell_pid, candidates }
}
