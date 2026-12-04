//! Windows implementation of [`super::Shell`]: taskbar discovery, app-bar, show/hide, focus, hook, hidden window,
//! message loop, process handles, build number (docs/taskbar-hide-restore.md 9.1). The only module that may use
//! `unsafe` and the `windows` crate. Build steps 4 to 7.
//!
//! Step 4 is read-only: discovery, `ABM_GETSTATE`, monitors, build number, the single-instance probe. Everything that
//! changes the desktop (`set_autohide`, `hide_async`, `show_async`, focus) stays a stub until step 5.
//!
//! The module name shadows the crate, so the crate is written `::windows` here.

mod wnd;

use super::{MonitorInfo, Rect, Shell, Snapshot, Taskbar, WindowInfo, WindowsVersion};
use crate::{Error, Result};
use ::windows::core::{w, PCWSTR};
use ::windows::Wdk::System::SystemServices::RtlGetVersion;
use ::windows::Win32::Foundation::{CloseHandle, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, LPARAM, RECT};
use ::windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use ::windows::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_WRITE, OPEN_EXISTING};
use ::windows::Win32::System::Console::{
    AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_HANDLE, STD_OUTPUT_HANDLE,
};
use ::windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use ::windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use ::windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use ::windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA};
use ::windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsHungAppWindow};
use ::windows::core::BOOL;
use std::mem::size_of;

/// Name of the single-instance mutex (decision D7). Step 4 only probes it; step 7 creates it.
const MUTEX_NAME: PCWSTR = w!("Local\\desktop-but-better.dbb");

/// The real [`Shell`]. Holds the taskbar cache of 5.1.
#[derive(Debug, Default)]
pub struct WinShell {
    cache: Vec<Taskbar>,
    stale: bool,
}

impl WinShell {
    pub fn new() -> Self {
        Self { cache: Vec::new(), stale: true }
    }

    fn rebuild(&mut self) {
        self.cache = wnd::discover()
            .candidates
            .into_iter()
            .filter(|c| c.rejected.is_none())
            .map(|c| Taskbar { hwnd: c.hwnd, is_primary: c.class == wnd::PRIMARY_CLASS })
            .collect();
        self.stale = false;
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
        // SAFETY: IsHungAppWindow accepts any handle value and does not wait on the window.
        unsafe { IsHungAppWindow(wnd::hwnd(t.hwnd)) }.as_bool()
    }

    fn autohide(&self) -> Option<bool> {
        if self.cache.is_empty() {
            return None;
        }
        Some(abm_state() & ABS_AUTOHIDE as usize != 0)
    }

    fn set_autohide(&self, _on: bool) -> Result<()> {
        Err(Error::NotImplemented("set_autohide (build step 5)"))
    }

    fn hide_async(&self, _t: &Taskbar) -> Result<()> {
        Err(Error::NotImplemented("hide_async (build step 5)"))
    }

    fn show_async(&self, _t: &Taskbar) -> Result<()> {
        Err(Error::NotImplemented("show_async (build step 5)"))
    }

    fn taskbar_is_foreground(&self) -> bool {
        // SAFETY: no arguments.
        let fg = wnd::raw(unsafe { GetForegroundWindow() });
        fg != 0 && self.cache.iter().any(|t| t.hwnd == fg)
    }

    fn move_focus_to_desktop(&self) -> Result<()> {
        Err(Error::NotImplemented("move_focus_to_desktop (build step 5)"))
    }
}

/// Raw `ABM_GETSTATE` value. Needs only `cbSize` (3.2); since Windows 7 it never reports always-on-top.
fn abm_state() -> usize {
    let mut data = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
    // SAFETY: `data` outlives the call and `cbSize` is set.
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) }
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
fn instance_running() -> bool {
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
        abm_state: abm_state(),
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
