use super::*;
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

#[test]
fn the_window_is_off_every_monitor_only_for_the_offscreen_variant() {
    let region = Region {
        x: 40,
        y: -10,
        w: 300,
        h: 60,
    };
    assert_eq!(position(region, HideMode::Cloak), (40, -10));
    assert_eq!(position(region, HideMode::Under), (40, -10));
    assert_eq!(
        position(region, HideMode::Offscreen),
        (OFFSCREEN, OFFSCREEN)
    );
}

#[test]
fn a_hidden_window_can_be_made_and_destroyed() {
    let region = Region {
        x: 0,
        y: 0,
        w: 64,
        h: 32,
    };
    let hwnd = create_hidden_window(region).expect("a window");
    // SAFETY: the window was made above, on this thread.
    let _ = unsafe { DestroyWindow(hwnd) };
}
