use super::*;

#[test]
fn idle_win_down_passes_masks_and_arms_the_mouse() {
    for vk in [VK_LWIN, VK_RWIN] {
        let mut m = Machine::new();
        let v = m.key(dn(vk, 0), IDLE);
        assert_eq!(
            v,
            Verdict {
                mask: true,
                tap: Tap::Down,
                mouse: MouseHook::Arm,
                ..Verdict::PASS
            }
        );
    }
}

#[test]
fn idle_win_down_otherwise_passes_without_mask() {
    let mut m = Machine::new();
    let alt = KeyIn {
        alt: true,
        ..dn(VK_LWIN, 0)
    };
    assert_eq!(m.key(alt, IDLE), Verdict::PASS);
    assert_eq!(
        m.key(up(VK_LWIN, 50), IDLE),
        Verdict::PASS,
        "no Open after a passed down"
    );
    let mut m = Machine::new();
    assert_eq!(
        m.key(
            dn(VK_LWIN, 0),
            Facts {
                active: false,
                ..IDLE
            }
        ),
        Verdict::PASS
    );
    assert_eq!(m.key(up(VK_LWIN, 50), IDLE), Verdict::PASS);
}

#[test]
fn a_second_win_while_one_is_down_unprotected_is_not_armed() {
    let mut m = Machine::new();
    // Ctrl+Win passes; Ctrl is released; the right Win follows while the left one is still down.
    m.key(
        KeyIn {
            ctrl: true,
            ..dn(VK_LWIN, 0)
        },
        IDLE,
    );
    let rwin = KeyIn {
        wins_down: 1,
        ..dn(VK_RWIN, 20)
    };
    assert_eq!(m.key(rwin, IDLE), Verdict::PASS);
}

#[test]
fn win_repeat_down_passes_and_keeps_the_hold_clean() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    for t in [500, 530, 560] {
        assert_eq!(m.key(rep(VK_LWIN, t), IDLE), Verdict::PASS);
    }
    assert_eq!(
        m.key(up(VK_LWIN, 600), IDLE).post,
        open_cmd(1, Trigger::WinKey)
    );
}

#[test]
fn a_repeat_win_down_in_idle_passes() {
    let mut m = Machine::new();
    assert_eq!(m.key(rep(VK_LWIN, 0), IDLE), Verdict::PASS);
}

#[test]
fn any_other_key_makes_the_hold_unclean_and_passes() {
    let others = [
        with_wins(dn(E, 10), 1),
        with_wins(dn(L, 10), 1),
        with_wins(dn(LEFT, 10), 1),
        with_wins(dn(SHIFT, 10), 1),
        with_wins(dn(VK_RWIN, 10), 1),
        with_wins(dn(TAB, 10), 1),
    ];
    for other in others {
        let mut m = Machine::new();
        m.key(dn(VK_LWIN, 0), IDLE);
        let v = m.key(other, IDLE);
        assert_eq!(v, Verdict::PASS, "{other:?} passes with no effect");
        let v = m.key(up(VK_LWIN, 100), IDLE);
        assert_eq!(v.post, None, "{other:?} spoils the hold");
        assert_eq!(v.mouse, MouseHook::Disarm);
        assert!(!v.swallow);
    }
}

#[test]
fn the_up_of_a_key_held_from_before_win_does_not_spoil_the_hold() {
    // W is held before Win (a game): its up in the hold passes and the Win tap still opens, with the real up replaced.
    let mut m = Machine::new();
    m.key(dn(A, 0), IDLE);
    assert!(m.key(dn(VK_LWIN, 10), IDLE).mask);
    assert_eq!(m.key(with_wins(up(A, 40), 1), IDLE), Verdict::PASS);
    let v = m.key(up(VK_LWIN, 80), IDLE);
    assert_eq!(v.post, open_cmd(1, Trigger::WinKey));
    assert_eq!(v.tap, Tap::Up);
}

#[test]
fn a_chord_stays_a_chord_when_its_key_up_comes_in_the_hold() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    m.key(with_wins(dn(E, 10), 1), IDLE);
    assert_eq!(m.key(with_wins(up(E, 20), 1), IDLE), Verdict::PASS);
    let v = m.key(up(VK_LWIN, 30), IDLE);
    assert_eq!((v.post, v.tap), (None, Tap::No), "the real up passes");
}

#[test]
fn shortcuts_with_win_open_nothing() {
    // Win+E, Win+L, Win+Shift+S, Win+Left, Copilot (Win+Shift+F23), both Win keys.
    let sequences: [&[KeyIn]; 6] = [
        &[dn(VK_LWIN, 0), dn(E, 10), up(E, 20), up(VK_LWIN, 30)],
        &[dn(VK_LWIN, 0), dn(L, 10), up(VK_LWIN, 20), up(L, 30)],
        &[
            dn(VK_LWIN, 0),
            dn(SHIFT, 10),
            dn(S, 20),
            up(S, 30),
            up(SHIFT, 40),
            up(VK_LWIN, 50),
        ],
        &[
            dn(VK_LWIN, 0),
            dn(LEFT, 10),
            rep(LEFT, 20),
            up(LEFT, 30),
            up(VK_LWIN, 40),
        ],
        &[
            dn(VK_LWIN, 0),
            dn(SHIFT, 10),
            dn(F23, 20),
            up(F23, 30),
            up(SHIFT, 40),
            up(VK_LWIN, 50),
        ],
        &[
            dn(VK_LWIN, 0),
            with_wins(dn(VK_RWIN, 10), 1),
            up(VK_RWIN, 20),
            up(VK_LWIN, 30),
        ],
    ];
    for seq in sequences {
        let mut m = Machine::new();
        for k in seq {
            // The left Win key is physically down during the hold.
            let k = if k.up { *k } else { with_wins(*k, 1) };
            let v = m.key(k, IDLE);
            assert_eq!(v.post, None, "{seq:?}");
            assert!(!v.swallow);
        }
        assert!(!m.is_opening());
    }
}

#[test]
fn win_click_and_win_wheel_are_shortcuts() {
    for ev in [Mouse::Button, Mouse::Wheel] {
        let mut m = Machine::new();
        m.key(dn(VK_RWIN, 0), IDLE);
        assert_eq!(m.mouse(ev, 100, true), MouseHook::Keep);
        let v = m.key(up(VK_RWIN, 200), IDLE);
        assert_eq!((v.post, v.mouse), (None, MouseHook::Disarm));
    }
}

#[test]
fn a_mouse_event_without_win_down_resets_the_machine() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    assert_eq!(m.mouse(Mouse::Button, 100, false), MouseHook::Disarm);
    // Idle again: the next Win press is armed afresh, the lost up is not needed.
    let v = m.key(dn(VK_LWIN, 5000), IDLE);
    assert_eq!((v.mask, v.mouse), (true, MouseHook::Arm));
    // Outside a hold a mouse event only asks the hook to go.
    let mut m = Machine::new();
    assert_eq!(m.mouse(Mouse::Wheel, 0, false), MouseHook::Disarm);
}

#[test]
fn win_up_clean_with_the_panel_closed_posts_open_and_waits_for_the_post() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    let v = m.key(up(VK_LWIN, 80), IDLE);
    assert_eq!(
        v,
        Verdict {
            tap: Tap::Up,
            mouse: MouseHook::Disarm,
            post: open_cmd(1, Trigger::WinKey),
            ..Verdict::PASS
        }
    );
    assert!(!m.is_opening(), "Opening only after the post is reported");
    m.posted(true);
    assert!(m.is_opening());
}

#[test]
fn a_failed_post_goes_back_to_idle() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    m.key(up(VK_LWIN, 80), IDLE);
    m.posted(false);
    assert!(!m.is_opening());
    assert_eq!(m.key(dn(A, 90), IDLE), Verdict::PASS);
}

#[test]
fn win_up_clean_with_the_panel_open_posts_close() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), OPEN);
    let v = m.key(up(VK_LWIN, 80), OPEN);
    assert_eq!(
        v,
        Verdict {
            tap: Tap::Up,
            mouse: MouseHook::Disarm,
            post: Some(Cmd::Close { seq: 0 }),
            ..Verdict::PASS
        }
    );
    m.posted(true);
    assert!(!m.is_opening(), "a close holds no type-ahead");
}

#[test]
fn a_second_clean_win_with_the_panel_open_closes_what_the_first_opened() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    m.timer();
    let acked = Facts {
        panel_open: true,
        acked: 1,
        ..IDLE
    };
    m.key(dn(VK_LWIN, t + 1000), acked);
    let v = m.key(up(VK_LWIN, t + 1060), acked);
    assert_eq!(v.post, Some(Cmd::Close { seq: 1 }));
}

#[test]
fn seq_counts_up_with_every_open() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    m.timer();
    let f = Facts { acked: 1, ..IDLE };
    m.key(dn(VK_RWIN, t + 100), f);
    let v = m.key(up(VK_RWIN, t + 150), f);
    assert_eq!(v.post, open_cmd(2, Trigger::WinKey));
}

#[test]
fn a_hold_longer_than_ten_seconds_is_not_clean_and_the_hook_goes_once() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    // An event right at the limit still counts as clean.
    assert_eq!(m.key(rep(VK_LWIN, HOLD_MAX_MS), IDLE), Verdict::PASS);
    let v = m.key(rep(VK_LWIN, HOLD_MAX_MS + 1), IDLE);
    assert_eq!(
        v,
        Verdict {
            mouse: MouseHook::Disarm,
            ..Verdict::PASS
        }
    );
    assert_eq!(
        m.key(rep(VK_LWIN, HOLD_MAX_MS + 100), IDLE).mouse,
        MouseHook::Keep,
        "disarmed once"
    );
    let v = m.key(up(VK_LWIN, HOLD_MAX_MS + 200), IDLE);
    assert_eq!(v.post, None);
}

#[test]
fn a_mouse_event_after_ten_seconds_disarms() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 100), IDLE);
    assert_eq!(
        m.mouse(Mouse::Wheel, 100 + HOLD_MAX_MS + 1, true),
        MouseHook::Disarm
    );
    assert_eq!(
        m.mouse(Mouse::Wheel, 100 + HOLD_MAX_MS + 2, true),
        MouseHook::Disarm,
        "disarm is idempotent: every state but an armed hold answers it"
    );
}

#[test]
fn the_clock_wrapping_keeps_a_short_hold_clean() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, u32::MAX - 20), IDLE);
    assert_eq!(
        m.key(up(VK_LWIN, 30), IDLE).post,
        open_cmd(1, Trigger::WinKey)
    );
}

#[test]
fn a_win_down_after_a_lost_up_starts_a_new_hold() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    let v = m.key(dn(VK_LWIN, 3000), IDLE);
    assert_eq!((v.mask, v.mouse), (true, MouseHook::Arm));
    assert!(m.key(up(VK_LWIN, 3050), IDLE).post.is_some());
}

#[test]
fn tap_marks_the_start_and_the_end_of_a_hold_and_nothing_else() {
    let mut m = Machine::new();
    assert_eq!(m.key(dn(VK_LWIN, 0), IDLE).tap, Tap::Down);
    assert_eq!(m.key(rep(VK_LWIN, 500), IDLE).tap, Tap::No);
    // A key held down during the hold spoils the tap, and makes the hold a shortcut: its real up is left alone.
    assert_eq!(m.key(with_wins(dn(E, 600), 1), IDLE).tap, Tap::No);
    assert_eq!(m.key(up(E, 650), IDLE).tap, Tap::No);
    let v = m.key(up(VK_LWIN, 700), IDLE);
    assert_eq!((v.tap, v.swallow, v.post), (Tap::No, false, None));
    // A repeat and an up are no shortcut: the mask that waited for the up is owed.
    assert_eq!(m.key(dn(VK_LWIN, 800), IDLE).tap, Tap::Down);
    assert_eq!(m.key(up(A, 820), IDLE).tap, Tap::No);
    assert_eq!(m.key(rep(E, 830), IDLE).tap, Tap::No);
    let v = m.key(up(VK_LWIN, 850), IDLE);
    assert_eq!((v.tap, v.swallow, v.post), (Tap::Up, false, None));
    assert_eq!(
        m.key(up(VK_LWIN, 900), IDLE).tap,
        Tap::No,
        "one up per hold"
    );
}

#[test]
fn every_shortcut_with_win_keeps_its_real_up_and_an_unclean_hold_without_one_gets_the_tap_up() {
    for other in [
        with_wins(dn(E, 10), 1),
        with_wins(dn(L, 10), 1),
        with_wins(dn(LEFT, 10), 1),
        with_wins(dn(TAB, 10), 1),
    ] {
        let mut m = Machine::new();
        m.key(dn(VK_LWIN, 0), IDLE);
        m.key(other, IDLE);
        assert_eq!(m.key(up(VK_LWIN, 100), IDLE).tap, Tap::No, "{other:?}");
    }
    // A click (the scoped mouse hook) and a hold past the limit spoil the panel, not the replaced up.
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    assert_eq!(m.mouse(Mouse::Button, 50, true), MouseHook::Keep);
    assert_eq!(m.key(up(VK_LWIN, 100), IDLE).tap, Tap::Up);
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    assert_eq!(m.key(up(VK_LWIN, HOLD_MAX_MS + 1), IDLE).tap, Tap::Up);
}

#[test]
fn a_modifier_after_win_is_no_shortcut_and_the_up_is_replaced() {
    // Win, then Shift / Ctrl / Alt (generic and sided codes), release: no chord, so the mask owes its up.
    for modifier in [
        SHIFT,
        0xA0,
        0xA1,
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
        VK_RWIN,
    ] {
        let mut m = Machine::new();
        m.key(dn(VK_LWIN, 0), IDLE);
        let v = m.key(with_wins(dn(modifier, 10), 1), IDLE);
        assert_eq!(v, Verdict::PASS, "{modifier:#x}");
        m.key(up(modifier, 20), IDLE);
        let v = m.key(up(VK_LWIN, 30), IDLE);
        assert_eq!(v.tap, Tap::Up, "{modifier:#x}: the up is replaced");
        assert_eq!(v.post, None, "{modifier:#x}: the hold is not clean");
        assert!(!v.swallow);
    }
}

#[test]
fn win_shift_s_keeps_its_real_up() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    m.key(with_wins(dn(SHIFT, 10), 1), IDLE);
    m.key(with_wins(dn(S, 20), 1), IDLE);
    m.key(up(S, 30), IDLE);
    m.key(up(SHIFT, 40), IDLE);
    assert_eq!(m.key(up(VK_LWIN, 50), IDLE).tap, Tap::No);
    // The same with a modifier after the key: Win+S, then Ctrl.
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    m.key(with_wins(dn(S, 10), 1), IDLE);
    m.key(with_wins(dn(VK_LCONTROL, 20), 1), IDLE);
    assert_eq!(m.key(up(VK_LWIN, 50), IDLE).tap, Tap::No);
}

#[test]
fn ctrl_win_and_shift_win_hold_without_a_panel_or_a_mouse_hook_and_other_wins_have_no_hold() {
    for (ctrl, shift) in [(true, false), (false, true)] {
        let mut m = Machine::new();
        let k = KeyIn {
            ctrl,
            shift,
            ..dn(VK_LWIN, 0)
        };
        let v = m.key(k, OPEN);
        assert_eq!(
            v,
            Verdict {
                mask: true,
                tap: Tap::Down,
                ..Verdict::PASS
            },
            "a hold the mask may wait for, with no mouse hook"
        );
        let v = m.key(up(VK_LWIN, 50), OPEN);
        assert_eq!(
            v,
            Verdict {
                tap: Tap::Up,
                mouse: MouseHook::Disarm,
                ..Verdict::PASS
            },
            "the up is replaced but no panel opens or closes"
        );
        assert!(!m.is_opening());
        // With another key down it is a shortcut: the real up.
        let mut m = Machine::new();
        m.key(k, IDLE);
        m.key(with_wins(dn(LEFT, 10), 1), IDLE);
        assert_eq!(m.key(up(VK_LWIN, 50), IDLE).tap, Tap::No);
    }
    let mut m = Machine::new();
    let alt = KeyIn {
        alt: true,
        ..dn(VK_LWIN, 100)
    };
    assert_eq!(m.key(alt, IDLE).tap, Tap::No);
    assert_eq!(m.key(up(VK_LWIN, 150), IDLE).tap, Tap::No);
}
