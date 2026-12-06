//! Which windows DWM animates at all.
//!
//! Only a window with a system frame animates (the measured matrix, `docs/live-backdrop.md`):
//! `WS_POPUP` windows (also with a class drop shadow), tool windows (`WS_EX_TOOLWINDOW`), layered
//! windows and windows with `DWMWA_TRANSITIONS_FORCEDISABLED` appear, vanish, minimise and
//! maximise in one frame. The last attribute is set-only, so those windows cannot be told apart
//! and get a short synthetic animation they should not have.

use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, GWL_EXSTYLE, GWL_STYLE, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
};

use crate::backdrop::fidelity::hwnd;

/// `WS_CAPTION` = `WS_BORDER | WS_DLGFRAME`.
const WS_CAPTION_BITS: u32 = 0x00C0_0000;

/// Whether DWM plays its open, hide and close animations for a window with these styles: a system
/// frame (`WS_CAPTION`: a `WS_OVERLAPPEDWINDOW`, an owned dialog), not a tool window, not layered.
pub fn animates_by_style(style: u32, ex_style: u32) -> bool {
    style & WS_CAPTION_BITS == WS_CAPTION_BITS
        && ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_LAYERED.0) == 0
}

/// [`animates_by_style`] for window `h` (`HWND` as an integer); false for a window that is gone.
pub fn animates(h: isize) -> bool {
    // SAFETY: plain calls with a handle by value; a stale handle gives 0.
    let (style, ex) = unsafe {
        (
            GetWindowLongPtrW(hwnd(h), GWL_STYLE) as u32,
            GetWindowLongPtrW(hwnd(h), GWL_EXSTYLE) as u32,
        )
    };
    animates_by_style(style, ex)
}

/// Whether DWM animates a test window of this kind name (`framed`, `dialog`, `popup`, `tool`,
/// ...: the matrix names of the measurement harness).
pub fn kind_is_animated(kind: &str) -> bool {
    matches!(kind, "framed" | "dialog")
}

#[cfg(test)]
mod tests;
