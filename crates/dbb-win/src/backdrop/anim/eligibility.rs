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
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        WINDOW_STYLE, WS_CAPTION, WS_EX_DLGMODALFRAME, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_SYSMENU,
    };

    #[test]
    fn only_windows_with_a_system_frame_animate() {
        let styles = |s: WINDOW_STYLE| s.0;
        // A framed window and an owned dialog (`WS_POPUP | WS_CAPTION`) animate.
        assert!(animates_by_style(styles(WS_OVERLAPPEDWINDOW), 0));
        assert!(animates_by_style(
            styles(WS_POPUP | WS_CAPTION | WS_SYSMENU),
            WS_EX_DLGMODALFRAME.0
        ));
        // A popup, a tool window and a layered window do not.
        assert!(!animates_by_style(styles(WS_POPUP), 0));
        assert!(!animates_by_style(
            styles(WS_OVERLAPPEDWINDOW),
            WS_EX_TOOLWINDOW.0
        ));
        assert!(!animates_by_style(
            styles(WS_OVERLAPPEDWINDOW),
            WS_EX_LAYERED.0
        ));
        assert!(!animates_by_style(styles(WS_POPUP), WS_EX_LAYERED.0));
        // A window that is gone has no styles.
        assert!(!animates_by_style(0, 0));
        // The message-only / thickframe-only styles of some apps are not "framed" (not measured).
        assert!(!animates_by_style(0x0004_0000, 0));
    }

    #[test]
    fn a_window_that_is_gone_does_not_animate() {
        assert!(!animates(1));
    }

    #[test]
    fn the_matrix_names_that_animate() {
        assert!(kind_is_animated("framed") && kind_is_animated("dialog"));
        assert!(!kind_is_animated("popup") && !kind_is_animated("tool"));
    }
}
