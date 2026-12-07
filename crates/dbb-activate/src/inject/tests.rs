use super::*;

#[test]
fn the_sequence_is_alt_down_the_unassigned_key_down_up_then_alt_up() {
    // Alt down, Alt up, then Ctrl was a lone Alt tap (the app in front opens its menu) and Ctrl is crouch in games.
    assert_eq!(
        SEQUENCE,
        [
            (VK_ALT, false),
            (VK_NOOP, false),
            (VK_NOOP, true),
            (VK_ALT, true)
        ]
    );
    assert_eq!(VK_NOOP, 0xE8);
    assert_eq!(sequence(false), SEQUENCE);
}

#[test]
fn with_alt_already_held_only_the_unassigned_key_is_tapped() {
    assert_eq!(sequence(true), [(VK_NOOP, false), (VK_NOOP, true)]);
}

#[test]
fn a_partial_send_is_undone_by_the_key_ups_of_what_went_down() {
    // Nothing went in, or everything did: nothing to release.
    assert!(unreleased(&SEQUENCE, 0).is_empty());
    assert!(unreleased(&SEQUENCE, 4).is_empty());
    assert_eq!(unreleased(&SEQUENCE, 1), [(VK_ALT, true)]);
    assert_eq!(
        unreleased(&SEQUENCE, 2),
        [(VK_NOOP, true), (VK_ALT, true)],
        "last pressed, first released"
    );
    assert_eq!(unreleased(&SEQUENCE, 3), [(VK_ALT, true)]);
    assert_eq!(unreleased(&SEQUENCE_ALT_HELD, 1), [(VK_NOOP, true)]);
    assert!(unreleased(&SEQUENCE_ALT_HELD, 2).is_empty());
}

#[test]
fn shift_ctrl_and_win_block_the_keys_but_alt_does_not() {
    let none = Held::default();
    assert!(!none.blocks_keys());
    for held in [
        Held {
            shift: true,
            ..none
        },
        Held { ctrl: true, ..none },
        Held { win: true, ..none },
    ] {
        assert!(held.blocks_keys(), "{held:?}");
    }
    assert!(!Held { alt: true, ..none }.blocks_keys());
}

#[test]
fn the_held_keys_are_named_for_the_log() {
    let held = Held {
        shift: true,
        ctrl: false,
        alt: true,
        win: true,
    };
    assert_eq!(held.to_string(), "Shift+Alt+Win");
}
