//! Small Win32 helpers: DPI awareness, display affinity, hiding, monitors, cursor, clocks,
//! and the global hotkey.

use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
};

use windows::{
    core::BOOL,
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::{
            Dwm::{
                DwmFlush, DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAK, DWMWA_CLOAKED,
                DWMWA_EXTENDED_FRAME_BOUNDS,
            },
            Gdi::{
                GetMonitorInfoW, MonitorFromPoint, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
            },
        },
        System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        UI::{
            HiDpi::{
                AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext,
                SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            },
            Input::KeyboardAndMouse::{RegisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT},
            WindowsAndMessaging::{
                GetCursorPos, GetMessageW, GetWindowDisplayAffinity, GetWindowRect, IsWindowVisible,
                SetWindowDisplayAffinity, SetWindowPos, ShowWindow, WindowFromPoint, MSG, SW_HIDE,
                SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
                WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_DISPLAY_AFFINITY, WM_HOTKEY,
            },
        },
    },
};
use winit::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};

/// Per-monitor DPI awareness v2, before any window exists, so that every coordinate in the
/// app (window rects, monitor rects, capture textures) is in physical pixels and the
/// desktop pixels around the glass stay aligned 1:1. winit would set the same, this makes it explicit.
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

/// Live backdrop only: keep the window out of every capture (WGC, desktop duplication,
/// screenshots) so the bubble never shows up in its own backdrop. `exclude = false` removes
/// the affinity again (`WDA_NONE`). NVIDIA's overlay treats any window with an affinity as
/// protected content and stops Instant Replay, so the default mode never calls this with `true`.
pub fn set_capture_exclusion(window: &Window, exclude: bool) -> Result<(), String> {
    let hwnd = hwnd_of(window).ok_or("no Win32 window handle")?;
    let affinity = if exclude {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    unsafe { SetWindowDisplayAffinity(hwnd, affinity) }.map_err(|e| e.to_string())
}

/// What `GetWindowDisplayAffinity` reports for the window, as `WDA_NONE (0x0)`.
pub fn display_affinity(window: &Window) -> String {
    let Some(hwnd) = hwnd_of(window) else {
        return "no handle".into();
    };
    let mut affinity = 0u32;
    match unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity) } {
        Ok(()) => {
            let name = match WINDOW_DISPLAY_AFFINITY(affinity) {
                WDA_NONE => "WDA_NONE",
                WDA_EXCLUDEFROMCAPTURE => "WDA_EXCLUDEFROMCAPTURE",
                _ => "other",
            };
            format!("{name} (0x{affinity:X})")
        }
        Err(e) => format!("error: {e}"),
    }
}

/// How the bubble is taken off the screen for a clean backdrop grab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HideMethod {
    /// `DWMWA_CLOAK`: DWM stops composing the window; no window state change, no animation.
    Cloak,
    /// `ShowWindow(SW_HIDE)` / `SW_SHOWNOACTIVATE`.
    Hide,
}

impl HideMethod {
    pub fn name(self) -> &'static str {
        match self {
            HideMethod::Cloak => "cloak",
            HideMethod::Hide => "hide",
        }
    }
}

pub fn hide(window: &Window, method: HideMethod) -> Result<(), String> {
    set_hidden(window, method, true)
}

/// Brings the window back without activating it.
pub fn show(window: &Window, method: HideMethod) -> Result<(), String> {
    set_hidden(window, method, false)
}

/// How many times the bubble was taken off the screen (cloak or hide), ever. The drop self-test
/// compares it before and after a drop: a flicker-free drop must not move it.
pub static HIDE_CALLS: AtomicU64 = AtomicU64::new(0);

/// A rectangle as `(left, top, right, bottom)` in virtual-desktop physical pixels.
pub type Edges = (i32, i32, i32, i32);

/// Everything the window can show on screen: `GetWindowRect` united with the DWM extended
/// frame bounds (they differ by a shadow or a resize border on some windows). Physical pixels,
/// because the process is per-monitor DPI aware v2.
pub fn window_rect(window: &Window) -> Option<Edges> {
    let hwnd = hwnd_of(window)?;
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    let mut out = (r.left, r.top, r.right, r.bottom);
    let mut f = RECT::default();
    let frame = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut f as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if frame.is_ok() {
        out = (
            out.0.min(f.left),
            out.1.min(f.top),
            out.2.max(f.right),
            out.3.max(f.bottom),
        );
    }
    Some(out)
}

/// `GetWindowRect` alone: where the window is, without the DWM frame bounds union of
/// `window_rect`. For a borderless window this is its client rect on the virtual desktop.
pub fn raw_window_rect(window: &Window) -> Option<Edges> {
    let hwnd = hwnd_of(window)?;
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    Some((r.left, r.top, r.right, r.bottom))
}

/// Moves the window to `(x, y)` and, when `size` is given, resizes it to that outer size, in
/// one synchronous `SetWindowPos` (no activation, z-order untouched). winit's own
/// `set_outer_position` is asynchronous, which left the window at its old size for a while
/// after a resize.
pub fn set_window_rect(
    window: &Window,
    x: i32,
    y: i32,
    size: Option<(u32, u32)>,
) -> Result<(), String> {
    let hwnd = hwnd_of(window).ok_or("no Win32 window handle")?;
    let (w, h, flags) = match size {
        Some((w, h)) => (w as i32, h as i32, SWP_NOZORDER | SWP_NOACTIVATE),
        None => (0, 0, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE),
    };
    unsafe { SetWindowPos(hwnd, None, x, y, w, h, flags) }
        .map_err(|e| format!("SetWindowPos: {e}"))
}

/// `DWMWA_CLOAKED` as DWM reports it right now (any reason).
pub fn is_cloaked(window: &Window) -> bool {
    let Some(hwnd) = hwnd_of(window) else {
        return false;
    };
    let mut value = 0u32;
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut value as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        )
    }
    .is_ok()
        && value != 0
}

pub fn is_visible(window: &Window) -> bool {
    hwnd_of(window).is_some_and(|h| unsafe { IsWindowVisible(h) }.as_bool())
}

/// True when the thread runs per-monitor DPI aware v2, i.e. every rect above is in real device
/// pixels. If it ever were not, the caller widens its safety margin.
pub fn per_monitor_v2() -> bool {
    unsafe {
        AreDpiAwarenessContextsEqual(
            GetThreadDpiAwarenessContext(),
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
    }
    .as_bool()
}

fn set_hidden(window: &Window, method: HideMethod, hidden: bool) -> Result<(), String> {
    if hidden {
        HIDE_CALLS.fetch_add(1, Ordering::SeqCst);
    }
    let hwnd = hwnd_of(window).ok_or("no Win32 window handle")?;
    match method {
        HideMethod::Cloak => {
            let value = BOOL::from(hidden);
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
        HideMethod::Hide => {
            // The return value is the previous visibility, not an error.
            let _ = unsafe { ShowWindow(hwnd, if hidden { SW_HIDE } else { SW_SHOWNOACTIVATE }) };
            Ok(())
        }
    }
}

/// Blocks until DWM has presented its next frame: whatever was hidden or shown before the
/// call is part of the desktop image by the time it returns.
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
}

/// The monitor that contains a virtual-desktop point (nearest one if it is outside all).
pub fn monitor_at(x: i32, y: i32) -> Option<MonitorInfo> {
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    monitor_info(monitor)
}

pub fn monitor_info(monitor: HMONITOR) -> Option<MonitorInfo> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    let r = info.rcMonitor;
    Some(MonitorInfo {
        handle: monitor.0 as isize,
        x: r.left,
        y: r.top,
        w: (r.right - r.left) as u32,
        h: (r.bottom - r.top) as u32,
    })
}

/// The window handle as an integer, for comparing with `window_from_point`.
pub fn hwnd_value(window: &Window) -> Option<isize> {
    hwnd_of(window).map(|h| h.0 as isize)
}

/// The top-level window the system hit-tests at a virtual-desktop point (physical pixels):
/// what a click there would reach. A window that answers `WM_NCHITTEST` with `HTTRANSPARENT`
/// is skipped.
pub fn window_from_point(x: i32, y: i32) -> Option<isize> {
    let h = unsafe { WindowFromPoint(POINT { x, y }) };
    (!h.0.is_null()).then_some(h.0 as isize)
}

/// Cursor position in virtual-desktop physical pixels.
pub fn cursor_pos() -> Option<(i32, i32)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some((p.x, p.y))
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

/// The "refresh backdrop" hotkey, shown in the panel.
pub const HOTKEY_NAME: &str = "Ctrl+Alt+R";
const HOTKEY_ID: i32 = 0x6c61; // arbitrary
const VK_R: u32 = 0x52;

/// Registers the global hotkey on a thread of its own (hotkeys belong to the registering
/// thread's message queue, and winit's loop does not surface `WM_HOTKEY`). The thread
/// sleeps in `GetMessageW`; each press calls `on_press`. Returns once the registration
/// has succeeded or failed.
pub fn spawn_hotkey(on_press: impl Fn() + Send + 'static) -> Result<(), String> {
    let (tx, rx) = mpsc::channel::<Result<(), String>>();
    thread::Builder::new()
        .name("hotkey".into())
        .spawn(move || {
            let registered = unsafe {
                RegisterHotKey(None, HOTKEY_ID, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_R)
            };
            let ok = registered.is_ok();
            let _ = tx.send(registered.map_err(|e| format!("RegisterHotKey: {e}")));
            if !ok {
                return;
            }
            let mut msg = MSG::default();
            while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
                if msg.message == WM_HOTKEY {
                    on_press();
                }
            }
        })
        .map_err(|e| e.to_string())?;
    rx.recv().map_err(|e| e.to_string())?
}
