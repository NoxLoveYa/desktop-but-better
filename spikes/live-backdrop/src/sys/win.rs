//! Small Win32 helpers: DPI, cloak, monitors, clocks, cursor.

use std::ffi::c_void;

use windows::{
    core::BOOL,
    Win32::{
        Foundation::{HWND, POINT},
        Graphics::{
            Dwm::{DwmFlush, DwmSetWindowAttribute, DWMWA_CLOAK},
            Gdi::{
                EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromPoint, DEVMODEW,
                ENUM_CURRENT_SETTINGS, HMONITOR, MONITORINFO, MONITORINFOEXW,
                MONITOR_DEFAULTTONEAREST,
            },
        },
        System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        UI::{
            HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            Input::KeyboardAndMouse::{
                SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
                MOUSEINPUT,
            },
            WindowsAndMessaging::{
                DispatchMessageW, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
                MsgWaitForMultipleObjects, PeekMessageW, SetCursorPos, SetWindowLongPtrW,
                SetWindowPos, TranslateMessage, WindowFromPoint, GWL_EXSTYLE, HWND_TOPMOST, MSG,
                PM_REMOVE, QS_ALLINPUT, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
            },
        },
    },
};
use winit::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};

/// Per-monitor DPI awareness v2, before any window exists: every size and position in the
/// app is in physical pixels, so "74 px" is 74 device pixels on any monitor.
pub fn make_dpi_aware() {
    // Fails with "access denied" when the awareness is already set (manifest or winit).
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

pub fn hwnd_of(window: &Window) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

pub fn hwnd_from_value(value: isize) -> HWND {
    HWND(value as *mut c_void)
}

/// `DWMWA_CLOAK`: DWM stops composing the window; no window state change, no animation.
pub fn set_cloak(hwnd: HWND, cloaked: bool) -> Result<(), String> {
    let value = BOOL::from(cloaked);
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            &value as *const BOOL as *const c_void,
            std::mem::size_of::<BOOL>() as u32,
        )
    }
    .map_err(|e| format!("DWMWA_CLOAK: {e}"))
}

/// The window that has the keyboard focus, as an integer (0 when none).
pub fn foreground() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

/// Adds extended window styles (never activated, no taskbar button).
pub fn add_ex_style(hwnd: HWND, bits: u32) {
    let current = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, current | bits as isize) };
}

/// Puts the window on top of every other topmost window, without activating it.
pub fn raise_topmost(hwnd: HWND) {
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
}

/// Blocks until DWM has composed its next frame.
pub fn dwm_flush() {
    let _ = unsafe { DwmFlush() };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    /// `HMONITOR` as an integer, so it can be compared and sent between threads.
    pub handle: isize,
    /// Virtual-desktop rectangle in physical pixels.
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    /// Current refresh rate in Hz (0 when unknown).
    pub refresh_hz: u32,
}

/// The monitor that contains a virtual-desktop point (nearest one if it is outside all).
pub fn monitor_at(x: i32, y: i32) -> Option<MonitorInfo> {
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    monitor_info(monitor)
}

pub fn monitor_info(monitor: HMONITOR) -> Option<MonitorInfo> {
    let mut info = MONITORINFOEXW {
        monitorInfo: MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) }
        .as_bool()
    {
        return None;
    }
    let r = info.monitorInfo.rcMonitor;
    let mut mode = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let refresh_hz = if unsafe {
        EnumDisplaySettingsW(
            windows::core::PCWSTR(info.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut mode,
        )
    }
    .as_bool()
    {
        mode.dmDisplayFrequency
    } else {
        0
    };
    Some(MonitorInfo {
        handle: monitor.0 as isize,
        x: r.left,
        y: r.top,
        w: (r.right - r.left) as u32,
        h: (r.bottom - r.top) as u32,
        refresh_hz,
    })
}

/// Query-performance-counter time in 100 ns units, the clock of `SystemRelativeTime` on
/// capture frames.
pub fn qpc_100ns() -> i64 {
    let (mut counter, mut freq) = (0i64, 0i64);
    unsafe {
        let _ = QueryPerformanceCounter(&mut counter);
        let _ = QueryPerformanceFrequency(&mut freq);
    }
    if freq == 0 {
        return 0;
    }
    (counter as i128 * 10_000_000 / freq as i128) as i64
}

pub fn cursor_pos() -> Option<(i32, i32)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some((p.x, p.y))
}

pub fn set_cursor_pos(x: i32, y: i32) {
    let _ = unsafe { SetCursorPos(x, y) };
}

/// Dispatches this thread's pending messages (a Windows.UI.Composition `Compositor` and its
/// dispatcher queue only make progress while the thread pumps).
pub fn pump_messages() {
    let mut msg = MSG::default();
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Waits up to `timeout_ms` for a message to arrive on this thread (no busy loop).
pub fn wait_for_message(timeout_ms: u32) {
    unsafe {
        MsgWaitForMultipleObjects(None, false, timeout_ms, QS_ALLINPUT);
    }
}

/// The top-level window the system hit test finds at a point (0 when none).
pub fn window_at(x: i32, y: i32) -> isize {
    unsafe { WindowFromPoint(POINT { x, y }) }.0 as isize
}

/// One left click at the cursor position, injected like a real mouse (`SendInput`).
pub fn click_left() -> bool {
    let button = |flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let inputs = [button(MOUSEEVENTF_LEFTDOWN), button(MOUSEEVENTF_LEFTUP)];
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    sent == inputs.len() as u32
}
