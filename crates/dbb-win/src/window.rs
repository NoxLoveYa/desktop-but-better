//! Windows by `HWND`: where they are, whether they are shown, how they are taken off the screen
//! and what the system hit-tests at a point. Plain Win32 calls: a bar made of raw Win32 windows
//! uses them as they are, and [`hwnd_of`] reaches the handle of a winit window.

use std::ffi::c_void;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::{
    core::BOOL,
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Dwm::{
            DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAK, DWMWA_CLOAKED,
            DWMWA_EXTENDED_FRAME_BOUNDS,
        },
        UI::WindowsAndMessaging::{
            GetWindowDisplayAffinity, GetWindowRect, IsWindowVisible, SetWindowPos, ShowWindow,
            WindowFromPoint, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE,
            WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_DISPLAY_AFFINITY,
        },
    },
};

/// A rectangle as `(left, top, right, bottom)` in virtual-desktop physical pixels.
pub type Edges = (i32, i32, i32, i32);

/// The `HWND` of anything with a raw window handle (a winit `Window`, for one). `None` when the
/// handle is not a Win32 one.
pub fn hwnd_of(window: &impl HasWindowHandle) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// The window handle as an integer, for comparing with [`window_from_point`].
pub fn hwnd_value(window: &impl HasWindowHandle) -> Option<isize> {
    hwnd_of(window).map(|h| h.0 as isize)
}

/// Everything the window can show on screen: `GetWindowRect` united with the DWM extended
/// frame bounds (they differ by a shadow or a resize border on some windows). Physical pixels,
/// because the process is per-monitor DPI aware v2 (see [`crate::dpi`]).
pub fn window_rect(hwnd: HWND) -> Option<Edges> {
    let mut r = RECT::default();
    // SAFETY: `r` is a live local; the call only writes through the pointer.
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    let mut out = (r.left, r.top, r.right, r.bottom);
    let mut f = RECT::default();
    // SAFETY: `f` is a live local and the size passed is that of a `RECT`, which is what
    // `DWMWA_EXTENDED_FRAME_BOUNDS` writes.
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
/// [`window_rect`]. For a borderless window this is its client rect on the virtual desktop.
pub fn raw_window_rect(hwnd: HWND) -> Option<Edges> {
    let mut r = RECT::default();
    // SAFETY: `r` is a live local; the call only writes through the pointer.
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    Some((r.left, r.top, r.right, r.bottom))
}

/// Moves the window to `(x, y)` and, when `size` is given, resizes it to that outer size, in
/// one synchronous `SetWindowPos` (no activation, z-order untouched). winit's own
/// `set_outer_position` is asynchronous, which left the window at its old size for a while
/// after a resize.
pub fn set_window_rect(hwnd: HWND, x: i32, y: i32, size: Option<(u32, u32)>) -> Result<(), String> {
    let (w, h, flags) = match size {
        Some((w, h)) => (w as i32, h as i32, SWP_NOZORDER | SWP_NOACTIVATE),
        None => (0, 0, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE),
    };
    // SAFETY: a plain call with values only; a stale handle makes it fail, not misbehave.
    unsafe { SetWindowPos(hwnd, None, x, y, w, h, flags) }.map_err(|e| format!("SetWindowPos: {e}"))
}

/// `DWMWA_CLOAKED` as DWM reports it right now (any reason).
pub fn is_cloaked(hwnd: HWND) -> bool {
    let mut value = 0u32;
    // SAFETY: `value` is a live local and the size passed is that of a `u32`, which is what
    // `DWMWA_CLOAKED` writes.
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

/// `IsWindowVisible`: the window and all its parents have `WS_VISIBLE`. A cloaked window is
/// still visible in this sense; see [`is_cloaked`].
pub fn is_visible(hwnd: HWND) -> bool {
    // SAFETY: a plain call with a handle by value.
    unsafe { IsWindowVisible(hwnd) }.as_bool()
}

/// What `GetWindowDisplayAffinity` reports for the window, as `WDA_NONE (0x0)`. Read only:
/// setting an affinity makes NVIDIA's overlay treat the window as protected content, so the
/// product never does it (see the preview's README, "Findings").
pub fn display_affinity(hwnd: HWND) -> String {
    let mut affinity = 0u32;
    // SAFETY: `affinity` is a live local; the call only writes through the pointer.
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

/// How a window is taken off the screen, for example for a clean backdrop grab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HideMethod {
    /// `DWMWA_CLOAK`: DWM stops composing the window; no window state change, no animation.
    Cloak,
    /// `ShowWindow(SW_HIDE)` / `SW_SHOWNOACTIVATE`.
    Hide,
}

impl HideMethod {
    /// The word used on the command line and in logs.
    pub fn name(self) -> &'static str {
        match self {
            HideMethod::Cloak => "cloak",
            HideMethod::Hide => "hide",
        }
    }
}

/// Takes the window off the screen with `method`.
pub fn hide(hwnd: HWND, method: HideMethod) -> Result<(), String> {
    set_hidden(hwnd, method, true)
}

/// Brings the window back without activating it.
pub fn show(hwnd: HWND, method: HideMethod) -> Result<(), String> {
    set_hidden(hwnd, method, false)
}

fn set_hidden(hwnd: HWND, method: HideMethod, hidden: bool) -> Result<(), String> {
    match method {
        HideMethod::Cloak => {
            let value = BOOL::from(hidden);
            // SAFETY: `value` is a live local and the size passed is that of a `BOOL`, which
            // is what `DWMWA_CLOAK` reads.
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
            // SAFETY: a plain call with values only.
            let _ = unsafe { ShowWindow(hwnd, if hidden { SW_HIDE } else { SW_SHOWNOACTIVATE }) };
            Ok(())
        }
    }
}

/// The top-level window the system hit-tests at a virtual-desktop point (physical pixels):
/// what a click there would reach, as `hwnd_value` integers. A window that answers
/// `WM_NCHITTEST` with `HTTRANSPARENT` is skipped.
pub fn window_from_point(x: i32, y: i32) -> Option<isize> {
    // SAFETY: a plain call with a point by value.
    let h = unsafe { WindowFromPoint(POINT { x, y }) };
    (!h.0.is_null()).then_some(h.0 as isize)
}
