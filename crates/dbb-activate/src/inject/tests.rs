use super::*;

#[test]
fn the_sequence_is_alt_down_up_then_ctrl_down_up() {
    assert_eq!(
        SEQUENCE,
        [
            (VK_ALT, false),
            (VK_ALT, true),
            (VK_CTRL, false),
            (VK_CTRL, true)
        ]
    );
}

#[test]
fn the_flag_is_up_only_while_a_guard_lives_and_counts_overlaps() {
    // One test owns the counter: another test in this file would race it.
    assert!(!injecting());
    let a = InjectGuard::new();
    assert!(injecting());
    let b = InjectGuard::new();
    drop(a);
    assert!(injecting(), "the second activation is still sending");
    drop(b);
    assert!(!injecting());
}
