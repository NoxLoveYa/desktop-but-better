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
fn a_press_passed_on_by_a_popup_is_told_from_the_users_own_by_its_mark() {
    use windows::Win32::UI::WindowsAndMessaging::{WM_MOUSEMOVE, WM_RBUTTONUP};
    let marked = with_keys(0, 0x1 | MK_THROUGH);
    let plain = with_keys(0, 0x1);
    assert_eq!(through_change(WM_LBUTTONDOWN, marked), Some(true));
    assert_eq!(through_change(WM_RBUTTONDOWN, marked), Some(true));
    assert_eq!(through_change(WM_MBUTTONDOWN, marked), Some(true));
    // Another press ends the passed-on one's click; a release or a move says nothing.
    assert_eq!(through_change(WM_LBUTTONDOWN, plain), Some(false));
    assert_eq!(through_change(WM_LBUTTONUP, marked), None);
    assert_eq!(through_change(WM_MOUSEMOVE, marked), None);
    assert!(is_release(WM_LBUTTONUP) && is_release(WM_RBUTTONUP) && is_release(WM_MBUTTONUP));
    assert!(!is_release(WM_LBUTTONDOWN) && !is_release(WM_MOUSEMOVE));
    // The mark is no key flag a button message can carry, and the position stays where it was.
    assert_eq!(MK_THROUGH & 0x7F, 0);
    let lp = (7 << 16) | 300;
    assert_eq!(with_keys(lp, 0x1 | MK_THROUGH) as u32, lp as u32);
}

#[test]
fn the_bars_input_class_is_the_one_the_windows_are_made_with() {
    // SAFETY: `CLASS_INPUT` is a literal with its terminating zero.
    let class = unsafe { CLASS_INPUT.to_string() }.expect("a valid class name");
    assert!(is_bar_input(&class));
    assert!(!is_bar_input("DesktopButBetter.PopupInput"));
    assert!(!is_bar_input("DesktopButBetter.Dock"));
}
