//! Which windows take the press of a corner, and the packing of its position.

use super::*;

#[test]
fn only_the_bars_mouse_windows_take_the_press() {
    assert!(takes_press("DesktopButBetter.Input"));
    assert!(takes_press("DesktopButBetter.DockTrigger"));
    // Our own corner window, the click-through visible window, and other programs' windows do not.
    assert!(!takes_press("DesktopButBetter.Corner"));
    assert!(!takes_press("DesktopButBetter.Shell"));
    assert!(!takes_press("Shell_TrayWnd"));
    assert!(!takes_press(""));
}

#[test]
fn the_client_position_packs_x_low_and_y_high() {
    assert_eq!(client_lparam(POINT { x: 0, y: 0 }), 0);
    assert_eq!(client_lparam(POINT { x: 5, y: 7 }), (7 << 16) | 5);
    assert_eq!(
        client_lparam(POINT { x: 1919, y: 1079 }),
        (1079 << 16) | 1919
    );
}

#[test]
fn a_negative_client_coordinate_keeps_only_its_sixteen_bits() {
    let lparam = client_lparam(POINT { x: -1, y: -2 });
    assert_eq!(lparam & 0xFFFF, 0xFFFF);
    assert_eq!((lparam >> 16) & 0xFFFF, 0xFFFE);
}
