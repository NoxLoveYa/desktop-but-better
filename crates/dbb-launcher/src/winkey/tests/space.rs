use super::*;

const SPACE: u32 = 0x20;
const CTRL: u32 = 0x11;
const NOT_ACTIVE: Facts = Facts {
    active: false,
    ..IDLE
};

fn space_dn(time: u32) -> KeyIn {
    with_wins(dn(SPACE, time), 1)
}

fn swallowed() -> Verdict {
    Verdict {
        swallow: true,
        ..Verdict::PASS
    }
}

#[test]
fn win_space_swallows_both_space_events_and_ends_as_a_clean_tap() {
    let mut m = Machine::new();
    assert!(m.key(dn(VK_LWIN, 0), IDLE).mask);
    assert_eq!(m.key(space_dn(10), IDLE), swallowed());
    assert_eq!(m.key(with_wins(up(SPACE, 60), 1), IDLE), swallowed());
    let v = m.key(up(VK_LWIN, 80), IDLE);
    assert_eq!(v.tap, Tap::Up, "the Win up is replaced: Start stays shut");
    assert!(!v.swallow, "the machine never swallows a Win event");
    assert_eq!(v.post, open_cmd(1, Trigger::WinKey));
    m.posted(true);
    assert!(m.is_opening());
}

#[test]
fn win_space_repeats_are_swallowed_and_never_buffered() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    m.key(space_dn(10), IDLE);
    for t in [500, 530, 560] {
        assert_eq!(m.key(with_wins(rep(SPACE, t), 1), IDLE), swallowed());
    }
    assert_eq!(m.key(with_wins(up(SPACE, 600), 1), IDLE), swallowed());
    assert_eq!(
        m.key(up(VK_LWIN, 620), IDLE).post,
        open_cmd(1, Trigger::WinKey)
    );
}

#[test]
fn a_space_still_down_after_the_win_up_keeps_being_swallowed_until_its_up() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    m.key(space_dn(10), IDLE);
    m.key(up(VK_LWIN, 50), IDLE);
    m.posted(true);
    assert!(m.is_opening() && m.swallows_space());
    // The repeats are neither passed nor held for the panel; the up never passes alone. The hook's `WinState` keeps the
    // key it swallowed last across the Win up, so these arrive marked as repeats there too (`winstate` tests run the
    // whole sequence with `repeat: false` as the system reports it).
    for t in [100, 130, 160] {
        assert_eq!(m.key(rep(SPACE, t), IDLE), swallowed());
    }
    assert_eq!(m.key(up(SPACE, 200), IDLE), swallowed());
    assert!(!m.swallows_space());
    // The next Space is typing for the panel.
    let v = m.key(dn(SPACE, 300), IDLE);
    assert!(v.swallow && v.ahead == Ahead::Hold);
}

#[test]
fn win_space_toggles_like_a_win_tap_with_the_panel_open() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), OPEN);
    assert_eq!(m.key(space_dn(10), OPEN), swallowed());
    m.key(up(SPACE, 40), OPEN);
    assert_eq!(
        m.key(up(VK_LWIN, 60), OPEN).post,
        Some(Cmd::Close { seq: 0 })
    );
}

#[test]
fn win_space_opens_when_a_key_held_from_before_win_goes_up_in_the_hold() {
    // W is held before Win; its up comes before or after the Space down, the Space is still Win+Space.
    for up_before_space in [false, true] {
        let mut m = Machine::new();
        m.key(dn(A, 0), IDLE);
        m.key(dn(VK_LWIN, 10), IDLE);
        if up_before_space {
            assert_eq!(m.key(with_wins(up(A, 20), 1), IDLE), Verdict::PASS);
        }
        assert_eq!(m.key(space_dn(30), IDLE), swallowed(), "{up_before_space}");
        if !up_before_space {
            assert_eq!(m.key(with_wins(up(A, 40), 1), IDLE), Verdict::PASS);
        }
        let v = m.key(up(VK_LWIN, 80), IDLE);
        assert_eq!(v.post, open_cmd(1, Trigger::WinKey), "{up_before_space}");
        assert_eq!(v.tap, Tap::Up);
    }
}

#[test]
fn win_space_with_ctrl_shift_or_alt_passes_to_windows() {
    let ctrl = KeyIn {
        ctrl: true,
        ..space_dn(20)
    };
    let shift = KeyIn {
        shift: true,
        ..space_dn(20)
    };
    let alt = KeyIn {
        alt: true,
        ..space_dn(20)
    };
    // The modifier went down in the hold (or before it): the hold is not clean, or the flags say so.
    let sequences: [&[KeyIn]; 4] = [
        &[with_wins(dn(CTRL, 10), 1), ctrl],
        &[with_wins(dn(SHIFT, 10), 1), shift],
        &[with_wins(dn(0x12, 10), 1), alt],
        &[ctrl],
    ];
    for seq in sequences {
        let mut m = Machine::new();
        m.key(dn(VK_LWIN, 0), IDLE);
        for k in seq {
            let v = m.key(*k, IDLE);
            if k.vk == SPACE {
                assert_eq!(v, Verdict::PASS, "{k:?} passes");
            }
        }
        assert!(!m.swallows_space());
        assert_eq!(m.key(up(VK_LWIN, 100), IDLE).post, None, "{seq:?}");
    }
}

#[test]
fn win_shift_space_started_with_shift_down_passes() {
    // Shift first: the hold is masked but never a panel, so the Space is Windows'.
    let mut m = Machine::new();
    let win = KeyIn {
        shift: true,
        ..dn(VK_LWIN, 0)
    };
    m.key(win, IDLE);
    let space = KeyIn {
        shift: true,
        ..space_dn(10)
    };
    assert_eq!(m.key(space, IDLE), Verdict::PASS);
    assert_eq!(m.key(up(SPACE, 40), IDLE), Verdict::PASS);
}

#[test]
fn win_e_then_space_passes_with_its_repeats_and_up() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    assert_eq!(m.key(with_wins(dn(E, 10), 1), IDLE), Verdict::PASS);
    assert_eq!(m.key(space_dn(20), IDLE), Verdict::PASS);
    assert_eq!(m.key(with_wins(rep(SPACE, 40), 1), IDLE), Verdict::PASS);
    assert_eq!(m.key(up(SPACE, 60), IDLE), Verdict::PASS);
    let v = m.key(up(VK_LWIN, 80), IDLE);
    assert_eq!((v.post, v.tap), (None, Tap::No), "the real up passes");
}

#[test]
fn win_space_passes_when_the_launcher_is_off_or_inactive() {
    // Never active: the Win down passes, so does the Space.
    let mut m = Machine::new();
    assert_eq!(m.key(dn(VK_LWIN, 0), NOT_ACTIVE), Verdict::PASS);
    assert_eq!(m.key(space_dn(10), NOT_ACTIVE), Verdict::PASS);
    assert!(!m.swallows_space());
    // Active at the Win down, inactive when the Space comes (the setting went off, Sticky Keys came on).
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    assert_eq!(m.key(space_dn(10), NOT_ACTIVE), Verdict::PASS);
    assert!(!m.swallows_space());
    assert_eq!(m.key(up(SPACE, 40), NOT_ACTIVE), Verdict::PASS);
}

#[test]
fn a_space_down_after_a_click_or_a_long_hold_passes() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    m.mouse(Mouse::Button, 100, true);
    assert_eq!(m.key(space_dn(200), IDLE), Verdict::PASS);
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    let v = m.key(space_dn(HOLD_MAX_MS + 1), IDLE);
    assert!(!v.swallow, "a hold past the limit is no Win tap any more");
}

#[test]
fn a_fresh_space_press_after_a_lost_up_is_not_swallowed() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    m.key(space_dn(10), IDLE);
    m.key(up(VK_LWIN, 50), IDLE);
    m.posted(true);
    // The Space up never comes (a secure desktop, a switched session): the next real press is typing again.
    m.timer();
    let v = m.key(dn(SPACE, 5_000), IDLE);
    assert_eq!(v, Verdict::PASS);
    assert!(!m.swallows_space());
    assert_eq!(m.key(up(SPACE, 5_050), IDLE), Verdict::PASS);
}

#[test]
fn a_machine_that_starts_over_can_keep_swallowing_the_space() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    m.key(space_dn(10), IDLE);
    let mut fresh = Machine::with_seq(1).keeping_space(m.swallows_space());
    assert_eq!(fresh.key(rep(SPACE, 100), NOT_ACTIVE), swallowed());
    assert_eq!(fresh.key(up(SPACE, 150), NOT_ACTIVE), swallowed());
    assert_eq!(fresh.key(up(SPACE, 200), NOT_ACTIVE), Verdict::PASS);
}
