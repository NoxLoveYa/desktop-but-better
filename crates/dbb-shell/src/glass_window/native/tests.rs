use super::*;

#[test]
fn the_key_flags_go_above_the_position_and_leave_it_alone() {
    let lp = (7 << 16) | 300; // x 300, y 7
    let packed = with_keys(lp, 0x4 | 0x8 | 0x1);
    assert_eq!(packed as u32, lp as u32);
    assert_eq!((packed >> 32) as u32, 0xD);
    assert_eq!(with_keys(lp, 0), lp);
}

#[test]
fn a_sign_extended_position_does_not_leak_into_the_flags() {
    // x -10, y -3 as a 64-bit `lParam` that was sign-extended: the high half is not the position's.
    let lp =
        (((-3i32 as u32 as u64) << 16) | (-10i32 as u32 as u64 & 0xFFFF)) as u32 as i32 as isize;
    assert!(lp < 0);
    assert_eq!((with_keys(lp, 0x4) >> 32) as u32, 0x4);
}

#[test]
fn only_the_low_word_of_wparam_is_a_flag() {
    assert_eq!((with_keys(0, 0x1_0000) >> 32) as u32, 0);
    assert_eq!((with_keys(0, 0xFFFF_0008) >> 32) as u32, 0x8);
}

#[test]
fn the_buttons_messages_are_told_into_presses_and_releases() {
    use windows::Win32::UI::WindowsAndMessaging::{WM_MOUSEMOVE, WM_RBUTTONUP};
    assert!(is_press(WM_LBUTTONDOWN) && is_press(WM_RBUTTONDOWN) && is_press(WM_MBUTTONDOWN));
    assert!(!is_press(WM_LBUTTONUP) && !is_press(WM_MOUSEMOVE));
    assert!(is_release(WM_LBUTTONUP) && is_release(WM_RBUTTONUP) && is_release(WM_MBUTTONUP));
    assert!(!is_release(WM_LBUTTONDOWN) && !is_release(WM_MOUSEMOVE));
}

/// What `around_press` did for `msg`, in order: `dismiss`, `set(..)` and `route`; `closes` is what `dismiss` answers.
fn around(msg: u32, closes: bool) -> Vec<String> {
    use std::cell::RefCell;
    let log = RefCell::new(Vec::new());
    around_press(
        msg,
        || {
            log.borrow_mut().push("dismiss".to_string());
            closes
        },
        |on| log.borrow_mut().push(format!("set {on}")),
        || log.borrow_mut().push("route".to_string()),
    );
    log.into_inner()
}

#[test]
fn a_press_closes_the_panel_then_tells_it_then_routes() {
    use windows::Win32::UI::WindowsAndMessaging::WM_RBUTTONDOWN;
    assert_eq!(
        around(WM_LBUTTONDOWN, true),
        ["dismiss", "set true", "route"]
    );
    assert_eq!(
        around(WM_RBUTTONDOWN, false),
        ["dismiss", "set false", "route"],
        "a press that closed nothing is no press through"
    );
}

#[test]
fn a_release_routes_then_clears_and_closes_nothing() {
    assert_eq!(around(WM_LBUTTONUP, true), ["route", "set false"]);
}

#[test]
fn any_other_message_only_routes() {
    use windows::Win32::UI::WindowsAndMessaging::WM_MOUSEMOVE;
    assert_eq!(around(WM_MOUSEMOVE, true), ["route"]);
}
