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
