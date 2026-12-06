//! Window helpers and taskbar discovery (docs/taskbar-hide-restore.md 5.1). Read-only.
//!
//! Inside `crate::os` the module name `windows` shadows the crate: the crate is written `::windows`.

use super::super::{Rect, TaskbarInfo};
use crate::reveal;
use ::windows::core::{PCWSTR, PWSTR};
use ::windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use ::windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use ::windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetAncestor, GetClassNameW, GetDesktopWindow, GetForegroundWindow,
    GetShellWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow,
    IsWindow, IsWindowVisible, GA_PARENT, GA_ROOTOWNER,
};
use std::ffi::c_void;
use std::mem::size_of;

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
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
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
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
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

/// `DWMWA_CLOAKED` is not zero (a window of another virtual desktop, or one that an app cloaks while it is hidden).
fn is_cloaked(h: isize) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` outlives the call and the size is its own.
    let r = unsafe {
        DwmGetWindowAttribute(
            hwnd(h),
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
    };
    r.is_ok() && cloaked != 0
}

/// 3.6: how the guard sees the window `h` (docs/shell-design.md 3.6, [`reveal::classify`]), read now. `shell_pid` is the
/// validated shell process (`WinShell::shell_pid`); without one nothing counts as shell or taskbar. The reads that
/// decide an [`reveal::Surface::Ignored`] window come first; the process image only for a UWP `CoreWindow`.
pub fn surface(h: isize, shell_pid: Option<u32>) -> reveal::Surface {
    if !is_window(h) || !is_visible(h) || is_cloaked(h) {
        return reveal::Surface::Ignored;
    }
    let class = class_name(h);
    let pid = pid_tid(h).0;
    let exe = if reveal::needs_exe(&class) {
        image_file_name(pid).unwrap_or_default()
    } else {
        String::new()
    };
    // SAFETY: GetAncestor accepts any handle value.
    let root = raw(unsafe { GetAncestor(hwnd(h), GA_ROOTOWNER) });
    // A taskbar-class window of another process is no taskbar: the root owner must belong to the shell process too.
    let owner_is_taskbar = root != 0
        && root != h
        && shell_pid.is_some_and(|p| pid_tid(root).0 == p)
        && reveal::is_taskbar_window_class(&class_name(root));
    reveal::classify(&reveal::Window {
        exists: true,
        visible: true,
        cloaked: false,
        class: &class,
        exe: &exe,
        in_shell_process: pid != 0 && shell_pid == Some(pid),
        owner_is_taskbar,
    })
}

/// 3.6: how the guard sees the foreground window; nothing in the foreground is [`reveal::Surface::Ignored`].
pub fn foreground_surface(shell_pid: Option<u32>) -> reveal::Surface {
    // SAFETY: no arguments.
    let fg = raw(unsafe { GetForegroundWindow() });
    if fg == 0 {
        reveal::Surface::Ignored
    } else {
        surface(fg, shell_pid)
    }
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

/// The first pid, in z-order, that is no dead window (0) and whose image is explorer's: a taskbar-class window of
/// another process (ours, once we host the tray) in front of it must not hide it.
fn pick_explorer_pid(
    pids: impl IntoIterator<Item = u32>,
    is_explorer: impl Fn(u32) -> bool,
) -> Option<u32> {
    pids.into_iter().find(|pid| *pid != 0 && is_explorer(*pid))
}

/// The first `(hwnd, pid)` in z-order whose pid is `shell_pid`.
fn pick_owned(candidates: impl IntoIterator<Item = (isize, u32)>, shell_pid: u32) -> Option<isize> {
    candidates
        .into_iter()
        .find(|(_, pid)| *pid == shell_pid)
        .map(|(h, _)| h)
}

/// The primary taskbar window that explorer owns: the `Shell_TrayWnd` with an empty title whose pid is the shell
/// window's (when there is none, the first whose image is `explorer.exe`, as [`discover`]). `None` when explorer has
/// none. Never a window of another process with the same class, which `FindWindowW` would return first if it is in
/// front in z-order (our own tray host window).
pub fn explorer_primary_taskbar() -> Option<isize> {
    let windows: Vec<(isize, u32)> = find_all(PRIMARY_CLASS)
        .into_iter()
        .filter(|h| title(*h).is_empty())
        .map(|h| (h, pid_tid(h).0))
        .collect();
    let shell_hwnd = shell_window();
    let shell_pid = if shell_hwnd != 0 {
        Some(pid_tid(shell_hwnd).0).filter(|p| *p != 0)
    } else {
        None
    };
    pick_primary(windows, shell_pid, is_explorer_process)
}

/// The window of `windows` (z-order, `(hwnd, pid)`) that explorer owns: the first of the shell process `shell_pid`; with no
/// shell window (explorer restarting) the first whose process image is explorer's (`is_explorer`), so a taskbar-class
/// window of another process in front of it (our tray host's) is never taken.
fn pick_primary(
    windows: Vec<(isize, u32)>,
    shell_pid: Option<u32>,
    is_explorer: impl Fn(u32) -> bool,
) -> Option<isize> {
    let pid = shell_pid.or_else(|| pick_explorer_pid(windows.iter().map(|w| w.1), is_explorer))?;
    pick_owned(windows, pid)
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
    let mut shell_pid = (shell_hwnd != 0)
        .then(|| pid_tid(shell_hwnd).0)
        .filter(|p| *p != 0);

    let mut found: Vec<(isize, &str)> = find_all(PRIMARY_CLASS)
        .into_iter()
        .map(|h| (h, PRIMARY_CLASS))
        .collect();
    found.extend(
        find_all(SECONDARY_CLASS)
            .into_iter()
            .map(|h| (h, SECONDARY_CLASS)),
    );

    if shell_pid.is_none() {
        // No desktop window (explorer starting or gone): the first primary taskbar whose image is explorer.
        shell_pid = pick_explorer_pid(
            found
                .iter()
                .filter(|(_, c)| *c == PRIMARY_CLASS)
                .map(|(h, _)| pid_tid(*h).0),
            is_explorer_process,
        );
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
    Discovery {
        shell_hwnd,
        shell_pid,
        candidates,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_foreign_taskbar_class_window_in_front_does_not_hide_explorers() {
        // pid 7 is ours (in front in z-order), 0 a dead window, 42 explorer's.
        assert_eq!(pick_explorer_pid([7, 0, 42], |p| p == 42), Some(42));
        assert_eq!(pick_explorer_pid([42, 7], |p| p == 42), Some(42));
        assert_eq!(pick_explorer_pid([7, 8], |p| p == 42), None);
        assert_eq!(pick_explorer_pid([], |_| true), None);
        // A dead window (pid 0) is never explorer, whatever the image check says.
        assert_eq!(pick_explorer_pid([0], |_| true), None);
    }

    #[test]
    fn the_explorer_owned_taskbar_is_picked_by_pid_not_by_z_order() {
        assert_eq!(pick_owned([(0x10, 7), (0x20, 42)], 42), Some(0x20));
        assert_eq!(pick_owned([(0x10, 42), (0x20, 42)], 42), Some(0x10));
        assert_eq!(pick_owned([(0x10, 7)], 42), None);
        assert_eq!(pick_owned([], 42), None);
    }

    #[test]
    fn with_no_shell_window_the_first_taskbar_whose_image_is_explorer_is_picked_never_the_one_in_front_of_it(
    ) {
        // 0x10 is our tray host's window in front (pid 7), 0x20 a dead one (0), 0x30 explorer's (pid 42).
        let windows = vec![(0x10, 7), (0x20, 0), (0x30, 42)];
        // The shell window is gone (explorer restarting): by image.
        assert_eq!(pick_primary(windows.clone(), None, |p| p == 42), Some(0x30));
        // The shell window is there: by its process, whatever the image check says.
        assert_eq!(
            pick_primary(windows.clone(), Some(42), |_| false),
            Some(0x30)
        );
        assert_eq!(
            pick_primary(windows.clone(), Some(7), |_| false),
            Some(0x10)
        );
        // No explorer window at all (it is starting): nothing, not the foreign one.
        assert_eq!(pick_primary(windows, None, |p| p == 99), None);
        assert_eq!(pick_primary(vec![], None, |_| true), None);
    }
}
