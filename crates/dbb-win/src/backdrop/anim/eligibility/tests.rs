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
