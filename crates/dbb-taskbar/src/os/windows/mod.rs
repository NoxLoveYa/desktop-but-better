//! Windows implementation of [`super::Shell`]: taskbar discovery, app-bar, show/hide, focus, hook, hidden window,
//! message loop, process handles, build number (docs/taskbar-hide-restore.md 9.1). The only module that may use
//! `unsafe` and the `windows` crate. Build steps 4 to 7 (`proc`, `session` and `wait` are step 7).
//!
//! Discovery, `ABM_GETSTATE`, monitors, build number and the single-instance probe are read-only (step 4). Step 5 adds
//! what changes the desktop: `set_autohide` (`ABM_SETSTATE`), `hide_async` / `show_async` (`ShowWindowAsync`) and the
//! focus move. Only those, and only when the caller (`sweep`) asks.
//!
//! The module name shadows the crate, so the crate is written `::windows` here.

pub mod appbar_wire;
pub mod autostart;
pub mod proc;
pub mod run;
pub mod session;
pub mod ui;
pub mod wait;
mod wnd;

pub use wnd::explorer_primary_taskbar;

use super::{MonitorInfo, Rect, Shell, Snapshot, Taskbar, WindowInfo, WindowsVersion};
use crate::reveal::{pick_target, Point};
use crate::{Error, Result};
use ::windows::core::{w, PCWSTR};
use ::windows::Wdk::System::SystemServices::RtlGetVersion;
use ::windows::Win32::Foundation::{
    CloseHandle, FILETIME, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, LPARAM, POINT, RECT, STILL_ACTIVE,
};
use ::windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use ::windows::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_WRITE, OPEN_EXISTING};
use ::windows::Win32::System::Console::{
    AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_HANDLE, STD_OUTPUT_HANDLE,
};
use ::windows::Win32::System::SystemInformation::{GetTickCount64, OSVERSIONINFOW};
use ::windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, GetExitCodeProcess, GetProcessTimes, OpenMutexW, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, SYNCHRONIZATION_SYNCHRONIZE,
};
use ::windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use ::windows::Win32::UI::Shell::{
    SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE, APPBARDATA,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, SetForegroundWindow, ShowWindowAsync, SHOW_WINDOW_CMD, SW_HIDE, SW_SHOWNA,
};
use ::windows::core::BOOL;
use std::mem::size_of;

/// Name of the single-instance mutex (decision D7). `instance_running` only probes it; `proc::acquire_instance` creates it.
const MUTEX_NAME: PCWSTR = w!("Local\\desktop-but-better.dbb");

/// The real [`Shell`]. Holds the taskbar cache of 5.1.
#[derive(Debug, Default)]
pub struct WinShell {
    cache: Vec<Taskbar>,
    /// Process of the shell window at the last rebuild (5.1 step 1).
    shell_pid: Option<u32>,
    stale: bool,
}

impl WinShell {
    pub fn new() -> Self {
        Self { cache: Vec::new(), shell_pid: None, stale: true }
    }

    fn rebuild(&mut self) {
        let d = wnd::discover();
        self.shell_pid = d.shell_pid;
        self.cache = d
            .candidates
            .into_iter()
            .filter(|c| c.rejected.is_none())
            .map(|c| Taskbar { hwnd: c.hwnd, is_primary: c.class == wnd::PRIMARY_CLASS })
            .collect();
        self.stale = false;
    }

    /// The shell process as of the last rebuild; `None` when there is no (valid) taskbar.
    pub fn shell_pid(&self) -> Option<u32> {
        if self.cache.is_empty() { None } else { self.shell_pid }
    }
}

impl Shell for WinShell {
    fn taskbars(&mut self) -> &[Taskbar] {
        // 5.1: rebuild when empty, flagged, or a cached window is gone.
        if self.stale || self.cache.is_empty() || self.cache.iter().any(|t| !wnd::is_window(t.hwnd)) {
            self.rebuild();
        }
        &self.cache
    }

    fn invalidate(&mut self) {
        self.stale = true;
    }

    fn is_visible(&self, t: &Taskbar) -> bool {
        wnd::is_visible(t.hwnd)
    }

    fn is_hung(&self, t: &Taskbar) -> bool {
        wnd::is_hung(t.hwnd)
    }

    fn autohide(&self) -> Option<bool> {
        if self.cache.is_empty() {
            return None;
        }
        autohide_of(abm_state())
    }

    /// `ABM_SETSTATE` on the primary taskbar (3.2). Synchronous call into explorer: the caller checks `is_hung` first.
    /// `ABS_ALWAYSONTOP` is always set (always on since Windows 7); only `ABS_AUTOHIDE` follows `on`. The call always
    /// returns TRUE, so its answer says nothing; the confirm check reads the state later. `Err` when the send itself failed
    /// (explorer did not answer in time), so the caller keeps the state file.
    fn set_autohide(&self, on: bool) -> Result<()> {
        let primary = self
            .cache
            .iter()
            .find(|t| t.is_primary)
            .ok_or(Error::Os { code: 0, op: "ABM_SETSTATE (no primary taskbar)" })?;
        let flags = ABS_ALWAYSONTOP | if on { ABS_AUTOHIDE } else { 0 };
        let mut data = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: wnd::hwnd(primary.hwnd),
            lParam: LPARAM(flags as isize),
            ..Default::default()
        };
        sent_ok(app_bar_call(ABM_SETSTATE, &mut data))
    }

    /// `ShowWindowAsync(SW_HIDE)`: posts the request to the window's thread, never blocks on explorer (5.7 rule 4).
    fn hide_async(&self, t: &Taskbar) -> Result<()> {
        show_async_cmd(t, SW_HIDE, "ShowWindowAsync(SW_HIDE)")
    }

    /// `ShowWindowAsync(SW_SHOWNA)`: shows without activating (5.8 step 4).
    fn show_async(&self, t: &Taskbar) -> Result<()> {
        show_async_cmd(t, SW_SHOWNA, "ShowWindowAsync(SW_SHOWNA)")
    }

    fn taskbar_is_foreground(&self) -> bool {
        // SAFETY: no arguments.
        let fg = wnd::raw(unsafe { GetForegroundWindow() });
        fg != 0 && self.cache.iter().any(|t| t.hwnd == fg)
    }

    /// 5.3: `SetForegroundWindow(desktop)`, then check `GetForegroundWindow` once. If that failed and the taskbar is not
    /// hung, retry with our thread attached to the taskbar's thread, detached right after. No input is synthesized,
    /// nothing sleeps.
    fn move_focus_to_desktop(&self) -> Result<()> {
        let target = wnd::shell_window();
        if target == 0 {
            return Err(Error::Os { code: 0, op: "SetForegroundWindow (no desktop window)" });
        }
        // The window that has the focus now is the taskbar (the caller checked `taskbar_is_foreground`).
        focus_window(target, "SetForegroundWindow (the focus did not move)")
    }

    /// 3.6: the taskbar on the monitor of `point` (else the primary one) takes the focus, which makes explorer slide an
    /// auto-hidden taskbar in (like Win+T). A hung taskbar is skipped: the call would wait for it.
    fn focus_taskbar(&self, point: Option<Point>) -> Result<()> {
        let wanted = point.map(|(x, y)| {
            // SAFETY: a plain call; the nearest monitor is used when the point is on none.
            unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) }.0 as isize
        });
        let bars: Vec<(isize, bool, isize)> = self
            .cache
            .iter()
            // SAFETY: a plain call; a window that is gone gives the nearest monitor, never an error.
            .map(|t| (t.hwnd, t.is_primary, unsafe { MonitorFromWindow(wnd::hwnd(t.hwnd), MONITOR_DEFAULTTONEAREST) }.0 as isize))
            .collect();
        let target = pick_target(&bars, wanted).ok_or(Error::Os { code: 0, op: "SetForegroundWindow (no taskbar)" })?;
        if wnd::is_hung(target) {
            return Err(Error::Os { code: 0, op: "SetForegroundWindow (the taskbar is hung; no focus request)" });
        }
        focus_window(target, "SetForegroundWindow (the taskbar did not take the focus)")
    }

    fn foreground_surface(&self) -> crate::reveal::Surface {
        wnd::foreground_surface(self.shell_pid())
    }
}

/// `SetForegroundWindow(target)`; when Windows refuses, once more with our thread attached to the thread of the window
/// that has the focus now (5.3 step 3). Nothing is synthesized and nothing sleeps.
fn focus_window(target: isize, failed: &'static str) -> Result<()> {
    if try_set_foreground(target) {
        return Ok(());
    }
    // SAFETY: no arguments.
    let fg = wnd::raw(unsafe { GetForegroundWindow() });
    if fg != 0 && !wnd::is_hung(fg) {
        let (_, fg_tid) = wnd::pid_tid(fg);
        // SAFETY: no arguments.
        let our_tid = unsafe { GetCurrentThreadId() };
        if fg_tid != 0 && fg_tid != our_tid {
            // SAFETY: both ids are thread ids; the attached section is these two calls only (5.3 step 3).
            unsafe {
                let attached = AttachThreadInput(our_tid, fg_tid, true).as_bool();
                let ok = try_set_foreground(target);
                if attached {
                    let _ = AttachThreadInput(our_tid, fg_tid, false);
                }
                if ok {
                    return Ok(());
                }
            }
        }
    }
    Err(Error::Os { code: 0, op: failed })
}

/// `SetForegroundWindow(target)`, then trust only `GetForegroundWindow() == target` (the return value can mislead).
fn try_set_foreground(target: isize) -> bool {
    // SAFETY: plain calls; any handle value is accepted.
    unsafe {
        let _ = SetForegroundWindow(wnd::hwnd(target));
        wnd::raw(GetForegroundWindow()) == target
    }
}

fn show_async_cmd(t: &Taskbar, cmd: SHOW_WINDOW_CMD, op: &'static str) -> Result<()> {
    // SAFETY: ShowWindowAsync accepts any handle value; it posts a request and does not wait for the window.
    if unsafe { ShowWindowAsync(wnd::hwnd(t.hwnd), cmd) }.as_bool() {
        Ok(())
    } else {
        Err(Error::Os { code: ::windows::core::Error::from_thread().code().0, op })
    }
}

/// `GetTickCount64`: monotonic milliseconds (5.6).
pub fn now_ms() -> u64 {
    // SAFETY: no arguments.
    unsafe { GetTickCount64() }
}

/// Creation time of the live process `pid` as a `FILETIME` u64 (6.1). `None` if it cannot be opened, or has exited
/// (a handle held by someone else keeps an exited process openable, so the exit code is checked).
pub fn process_created(pid: u32) -> Option<u64> {
    // SAFETY: the handle is closed below; every out-pointer outlives its call.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut code = 0u32;
        let alive = GetExitCodeProcess(process, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32;
        let mut created = FILETIME::default();
        let (mut exit, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        let times = GetProcessTimes(process, &mut created, &mut exit, &mut kernel, &mut user).is_ok();
        let _ = CloseHandle(process);
        (alive && times).then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }
}

/// Raw `ABM_GETSTATE` value. Needs only `cbSize` (3.2); since Windows 7 it never reports always-on-top. `None` when the
/// send failed: a timeout is no state, and must not read as "auto-hide off".
fn abm_state() -> Option<usize> {
    let mut data = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
    app_bar_call(ABM_GETSTATE, &mut data)
}

/// The auto-hide flag of a raw `ABM_GETSTATE` answer; `None` (no answer) stays `None`.
fn autohide_of(state: Option<usize>) -> Option<bool> {
    state.map(|s| s & ABS_AUTOHIDE as usize != 0)
}

/// A send that got no answer is an error.
fn sent_ok(answer: Option<usize>) -> Result<()> {
    answer.map(|_| ()).ok_or(Error::Os { code: 0, op: "ABM_SETSTATE (explorer did not answer)" })
}

/// An app bar message without shared data, sent straight to explorer's own taskbar window with a timeout
/// (`appbar_wire`): `SHAppBarMessage` would send to whatever `FindWindow("Shell_TrayWnd")` finds first, which is our shell's
/// tray host while it runs, and wait for it without limit. `SHAppBarMessage` stays the fallback when explorer has no
/// such window, and is used as is whenever `FindWindow` finds explorer's own window (nobody hosts the tray): the restore
/// path keeps the documented call unless it would reach a host. `None` when the direct send failed (explorer did not
/// answer in time), or when explorer has no taskbar window but another window of that class exists (our host:
/// `SHAppBarMessage` would wait for it without limit): that is an error, never an answer.
fn app_bar_call(message: u32, data: &mut APPBARDATA) -> Option<usize> {
    // One lookup per call: the same window decides and receives.
    let explorer = wnd::explorer_primary_taskbar();
    match app_bar_route(explorer, find_tray_window()) {
        AppBarRoute::Direct(explorer) => appbar_wire::call_without_data(explorer, message, data),
        AppBarRoute::NoAnswer => None,
        // SAFETY: `data` outlives the call and `cbSize` is set (and `hWnd` where the message needs it).
        AppBarRoute::Shell => Some(unsafe { SHAppBarMessage(message, data) }),
    }
}

/// Where an app bar message goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppBarRoute {
    /// Straight to explorer's own taskbar window, with a timeout.
    Direct(isize),
    /// `SHAppBarMessage`: it reaches explorer's window, or finds none and returns at once.
    Shell,
    /// Nobody to ask that would answer: explorer has no taskbar window, and `SHAppBarMessage` would wait on a host.
    NoAnswer,
}

/// `explorer`: explorer's own primary taskbar, if it has one. `found`: what `FindWindow("Shell_TrayWnd")`, which
/// `SHAppBarMessage` uses, finds first.
fn app_bar_route(explorer: Option<isize>, found: Option<isize>) -> AppBarRoute {
    match (explorer, found) {
        (Some(explorer), Some(found)) if found != explorer => AppBarRoute::Direct(explorer), // a tray host in front
        (Some(_), _) | (None, None) => AppBarRoute::Shell,
        (None, Some(_)) => AppBarRoute::NoAnswer, // not explorer's (it has none): our host
    }
}

/// The window `FindWindow("Shell_TrayWnd")` finds, which `SHAppBarMessage` sends to.
fn find_tray_window() -> Option<isize> {
    use ::windows::core::w;
    use ::windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    // SAFETY: plain lookup with static strings.
    unsafe { FindWindowW(w!("Shell_TrayWnd"), ::windows::core::PCWSTR::null()) }.ok().map(|h| h.0 as isize)
}

/// Windows version from `RtlGetVersion` (14): independent of the application manifest.
pub fn version() -> Option<WindowsVersion> {
    let mut info = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    // SAFETY: `info` outlives the call and its size field is set.
    let status = unsafe { RtlGetVersion(&mut info) };
    status.is_ok().then_some(WindowsVersion {
        major: info.dwMajorVersion,
        minor: info.dwMinorVersion,
        build: info.dwBuildNumber,
    })
}

unsafe extern "system" fn collect_monitor(h: HMONITOR, _dc: HDC, _rc: *mut RECT, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the `&mut Vec<MonitorInfo>` that `monitors` passed to `EnumDisplayMonitors`, alive for the call.
    let out = unsafe { &mut *(data.0 as *mut Vec<MonitorInfo>) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a MONITORINFOEXW with `cbSize` set; a pointer to its first field is a valid MONITORINFO.
    if unsafe { GetMonitorInfoW(h, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) }.as_bool() {
        let m = &info.monitorInfo;
        let len = info.szDevice.iter().position(|c| *c == 0).unwrap_or(info.szDevice.len());
        out.push(MonitorInfo {
            primary: m.dwFlags & 1 != 0, // MONITORINFOF_PRIMARY
            device: String::from_utf16_lossy(&info.szDevice[..len]),
            rc_monitor: rect_of(&m.rcMonitor),
            rc_work: rect_of(&m.rcWork),
        });
    }
    true.into()
}

fn rect_of(r: &RECT) -> Rect {
    Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

fn monitors() -> Vec<MonitorInfo> {
    let mut out: Vec<MonitorInfo> = Vec::new();
    // SAFETY: the callback only runs during this call, and `out` outlives it.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(collect_monitor), LPARAM(&mut out as *mut _ as isize)) };
    out
}

/// The mutex exists (probe only: `OpenMutexW`, never create). Access denied also means it exists.
pub fn instance_running() -> bool {
    // SAFETY: the name is a NUL-terminated literal; the handle is closed at once.
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, MUTEX_NAME) } {
        Ok(h) => {
            // SAFETY: `h` was just opened and is not used again.
            let _ = unsafe { CloseHandle(h) };
            true
        }
        Err(e) => e.code() == ::windows::Win32::Foundation::ERROR_ACCESS_DENIED.to_hresult(),
    }
}

fn foreground() -> Option<WindowInfo> {
    // SAFETY: no arguments.
    let h = wnd::raw(unsafe { GetForegroundWindow() });
    (h != 0).then(|| WindowInfo { hwnd: h, class: wnd::class_name(h), title: wnd::title(h), pid: wnd::pid_tid(h).0 })
}

pub fn snapshot() -> Result<Snapshot> {
    // Real pixels instead of DPI-virtualised ones, so `rcMonitor` and `rcWork` match the display. Per-process setting,
    // not a desktop setting; it fails harmlessly when already set.
    // SAFETY: plain call with a constant.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let d = wnd::discover();
    Ok(Snapshot {
        version: version(),
        shell_hwnd: d.shell_hwnd,
        shell_pid: d.shell_pid,
        taskbars: d.candidates,
        abm_state: abm_state().unwrap_or(0), // diagnostics only: a failed read shows as 0
        monitors: monitors(),
        foreground: foreground(),
        instance_running: instance_running(),
    })
}

/// Attach to the console of the parent process, and give `stdout` / `stderr` a console handle when they have none.
/// Release builds use the `windows` subsystem, which starts without a console (build step 1 notes).
pub fn attach_parent_console() {
    // SAFETY: plain calls; handles opened here stay open for the life of the process.
    unsafe {
        // Redirected to a file or a pipe: the handles already work, and attaching would only risk them.
        if has_handle(STD_OUTPUT_HANDLE) && has_handle(STD_ERROR_HANDLE) {
            return;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
            return; // no parent console, or this process already has one
        }
        for which in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            if !has_handle(which) {
                if let Ok(h) = CreateFileW(
                    w!("CONOUT$"),
                    GENERIC_WRITE.0,
                    FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                ) {
                    let _ = SetStdHandle(which, h);
                }
            }
        }
    }
}

/// # Safety
/// Plain `GetStdHandle` call; unsafe only because the binding is.
unsafe fn has_handle(which: STD_HANDLE) -> bool {
    match unsafe { GetStdHandle(which) } {
        Ok(h) => h != HANDLE::default() && h != INVALID_HANDLE_VALUE,
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_send_that_got_no_answer_is_no_state_and_an_error() {
        // The timeout of `SendMessageTimeoutW` reaches here as `None`; it must not read as "auto-hide off".
        assert_eq!(autohide_of(None), None);
        assert!(sent_ok(None).is_err());
    }

    #[test]
    fn app_bar_messages_never_wait_on_a_host_without_a_limit() {
        // A tray host in front of explorer's own taskbar: direct send with a timeout.
        assert_eq!(app_bar_route(Some(1), Some(2)), AppBarRoute::Direct(1));
        // Nobody hosts: the documented call.
        assert_eq!(app_bar_route(Some(1), Some(1)), AppBarRoute::Shell);
        assert_eq!(app_bar_route(Some(1), None), AppBarRoute::Shell);
        // Explorer has no taskbar window and nobody else has one: `SHAppBarMessage` returns at once.
        assert_eq!(app_bar_route(None, None), AppBarRoute::Shell);
        // Explorer has none, our host has one: no answer, never a call that waits on the host.
        assert_eq!(app_bar_route(None, Some(2)), AppBarRoute::NoAnswer);
    }

    #[test]
    fn an_answer_gives_the_autohide_flag_and_a_successful_send() {
        assert_eq!(autohide_of(Some(0)), Some(false));
        assert_eq!(autohide_of(Some(ABS_AUTOHIDE as usize)), Some(true));
        assert_eq!(autohide_of(Some((ABS_AUTOHIDE | ABS_ALWAYSONTOP) as usize)), Some(true));
        // `ABM_SETSTATE` answers TRUE or 0; neither is a failure of the send.
        assert!(sent_ok(Some(0)).is_ok() && sent_ok(Some(1)).is_ok());
    }
}
