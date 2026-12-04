//! Small Win32 helpers: DPI, cloak, monitors, clocks, cursor.

use std::ffi::c_void;

use windows::{
    core::BOOL,
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::{
            Dwm::{DwmFlush, DwmSetWindowAttribute, DWMWA_CLOAK},
            Gdi::{
                EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromPoint, DEVMODEW,
                ENUM_CURRENT_SETTINGS, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
                MONITOR_DEFAULTTONEAREST,
            },
        },
        System::{
            Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
            Threading::{AttachThreadInput, GetCurrentThreadId},
        },
        UI::{
            HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            Input::KeyboardAndMouse::{
                SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
                MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
                MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, VK_F24,
            },
            WindowsAndMessaging::{
                BringWindowToTop, DispatchMessageW, GetCursorPos, GetForegroundWindow,
                GetSystemMetrics, GetWindowLongPtrW, GetWindowThreadProcessId,
                MsgWaitForMultipleObjects, PeekMessageW, SetCursorPos, SetForegroundWindow,
                SetWindowLongPtrW, SetWindowPos, SwitchToThisWindow, SystemParametersInfoW,
                TranslateMessage, WindowFromPoint, ANIMATIONINFO, GWL_EXSTYLE,
                HWND_TOPMOST, MSG, PM_REMOVE, QS_ALLINPUT, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
                SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_GETANIMATION, SPI_GETCLIENTAREAANIMATION,
                SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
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

/// Makes `hwnd` the foreground window although this process is not in the foreground (a test stands
/// in for a game being started). The foreground lock refuses a plain `SetForegroundWindow`, so, in
/// this order: (1) the calling thread attaches its input queue to the foreground thread's for the
/// call; (2) an input event is injected (a press and release of F24, a key nothing uses: "the
/// process that received the last input event" may take the foreground), then the call is
/// repeated; (3) `SwitchToThisWindow`. True when `hwnd` is the foreground window afterwards.
pub fn force_foreground(hwnd: HWND) -> bool {
    let is_foreground = || {
        for _ in 0..10 {
            if unsafe { GetForegroundWindow() } == hwnd {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        false
    };
    let me = unsafe { GetCurrentThreadId() };
    let fg = unsafe { GetForegroundWindow() };
    let fg_thread = if fg.0.is_null() {
        0
    } else {
        unsafe { GetWindowThreadProcessId(fg, None) }
    };
    let attached = fg_thread != 0
        && fg_thread != me
        && unsafe { AttachThreadInput(me, fg_thread, true) }.as_bool();
    let _ = unsafe { BringWindowToTop(hwnd) };
    let _ = unsafe { SetForegroundWindow(hwnd) };
    if attached {
        let _ = unsafe { AttachThreadInput(me, fg_thread, false) };
    }
    if is_foreground() {
        return true;
    }
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_F24,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let inputs = [key(Default::default()), key(KEYEVENTF_KEYUP)];
    let _ = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    let _ = unsafe { SetForegroundWindow(hwnd) };
    if is_foreground() {
        return true;
    }
    unsafe { SwitchToThisWindow(hwnd, true) };
    is_foreground()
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

/// A monitor that is not the primary one (the first by enumeration order), `None` on a one-monitor
/// desktop. The desktop tests that must not touch the primary monitor (a game may be running on it)
/// run here (`--monitor secondary`).
pub fn secondary_monitor() -> Option<MonitorInfo> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, lparam: LPARAM) -> BOOL {
        // Safety: `lparam` is the `&mut Vec<HMONITOR>` of `secondary_monitor`.
        let list = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
        list.push(m.0 as isize);
        BOOL(1)
    }
    let mut all: Vec<isize> = Vec::new();
    let _ = unsafe {
        EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut all as *mut Vec<isize> as isize))
    };
    let primary = monitor_at(0, 0)?.handle;
    all.into_iter()
        .filter(|&m| m != primary)
        .find_map(|m| monitor_info(HMONITOR(m as *mut c_void)))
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

/// The two animation switches of the user's settings, read (never written): `SPI_GETANIMATION`
/// (`ANIMATIONINFO.iMinAnimate`: "Animate windows when minimizing and maximizing") and
/// `SPI_GETCLIENTAREAANIMATION` ("Animation effects"). `None` when the query failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnimationSettings {
    pub min_animate: Option<bool>,
    pub client_area: Option<bool>,
}

impl AnimationSettings {
    pub fn read() -> Self {
        let mut info = ANIMATIONINFO {
            cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32,
            iMinAnimate: 0,
        };
        let min_animate = unsafe {
            SystemParametersInfoW(
                SPI_GETANIMATION,
                info.cbSize,
                Some(&mut info as *mut ANIMATIONINFO as *mut c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .ok()
        .map(|()| info.iMinAnimate != 0);
        let mut client = BOOL(0);
        let client_area = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some(&mut client as *mut BOOL as *mut c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .ok()
        .map(|()| client.as_bool());
        Self { min_animate, client_area }
    }

    /// `iMinAnimate=1 clientArea=1`, or `?` for a value that could not be read.
    pub fn describe(&self) -> String {
        let text = |v: Option<bool>| v.map_or("?".to_string(), |b| u8::from(b).to_string());
        format!("SPI_GETANIMATION.iMinAnimate={} SPI_GETCLIENTAREAANIMATION={}", text(self.min_animate), text(self.client_area))
    }
}

/// The work area of the primary monitor (the monitor without the taskbar) as
/// `(left, top, right, bottom)`.
pub fn work_area() -> Option<(i32, i32, i32, i32)> {
    let mut r = RECT::default();
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut r as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .ok()?;
    Some((r.left, r.top, r.right, r.bottom))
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

/// One left click at the virtual-desktop point `(x, y)`, injected like a real mouse in ONE
/// `SendInput` call (an absolute move, press and release), so a hand moving the real mouse at
/// the same time cannot take the cursor off the point between the move and the click.
pub fn click_at(x: i32, y: i32) -> bool {
    let (vx, vy) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        )
    };
    let (vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    let (nx, ny) = absolute_coords(x - vx, y - vy, vw, vh);
    let input = |dx, dy, flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let inputs = [
        input(
            nx,
            ny,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        ),
        input(0, 0, MOUSEEVENTF_LEFTDOWN),
        input(0, 0, MOUSEEVENTF_LEFTUP),
    ];
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    sent == inputs.len() as u32
}

/// Maps a pixel of a `w` x `h` virtual desktop (origin at the desktop's top-left) to the
/// 0..=65535 coordinates of an absolute mouse move, rounding to the pixel's centre.
pub fn absolute_coords(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    let map = |v: i32, size: i32| (((i64::from(v) * 2 + 1) * 65536) / (i64::from(size.max(1)) * 2)) as i32;
    (map(x, w), map(y, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_mouse_coordinates_hit_the_pixel_centre() {
        // A 2560x1440 desktop: pixel 0 is at 12.8 of 65536, the last column at 65523.2 and
        // the last row at 65513.4 (rounded down).
        let (x0, _) = absolute_coords(0, 0, 2560, 1440);
        let (x_last, y_last) = absolute_coords(2559, 1439, 2560, 1440);
        assert_eq!(x0, 12);
        assert_eq!((x_last, y_last), (65523, 65513));
        // The system maps it back to the same pixel: x * size / 65536 floors to the pixel.
        for x in [0, 1, 1280, 2559] {
            let (nx, _) = absolute_coords(x, 0, 2560, 1440);
            assert_eq!((i64::from(nx) * 2560 / 65536) as i32, x);
        }
        // A desktop that starts left of the primary monitor: coordinates are relative to it.
        let (nx, _) = absolute_coords(2560, 0, 5120, 1440);
        assert_eq!((i64::from(nx) * 5120 / 65536) as i32, 2560);
    }
}
