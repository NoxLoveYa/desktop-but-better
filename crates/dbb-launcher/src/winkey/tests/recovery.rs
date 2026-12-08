//! Lost ups, failed posts and restarts: the machine must always find its way back (audit findings 1 to 6).

use super::*;

#[test]
fn a_failed_post_forgets_the_open_and_only_the_next_win_press_goes_to_windows() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    assert!(m.key(up(VK_LWIN, 50), IDLE).post.is_some());
    m.posted(false);
    // Windows' turn, once. The UI never answered, and the machine does not call that stale.
    assert_eq!(m.key(dn(VK_LWIN, 10_000), IDLE), Verdict::PASS);
    assert_eq!(m.key(up(VK_LWIN, 10_050), IDLE), Verdict::PASS);
    let v = m.key(dn(VK_LWIN, 20_000), IDLE);
    assert_eq!((v.mask, v.mouse), (true, MouseHook::Arm));
    assert_eq!(
        m.key(up(VK_LWIN, 20_050), IDLE).post,
        open_cmd(2, Trigger::WinKey)
    );
}

#[test]
fn a_failed_ctrl_esc_post_also_sends_the_next_win_press_to_windows() {
    let mut m = Machine::new();
    m.key(ctrl_esc(0), IDLE);
    m.posted(false);
    m.key(up(VK_ESCAPE, 40), IDLE);
    assert_eq!(m.key(dn(VK_RWIN, 5000), IDLE), Verdict::PASS);
    m.key(up(VK_RWIN, 5050), IDLE);
    assert!(m.key(dn(VK_RWIN, 9000), IDLE).mask);
}

#[test]
fn a_posted_open_clears_the_windows_turn() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    m.key(up(VK_LWIN, 50), IDLE);
    m.posted(false);
    m.key(ctrl_esc(1000), IDLE);
    m.posted(true);
    m.key(up(VK_ESCAPE, 1040), IDLE);
    m.timer();
    let f = Facts { acked: 2, ..IDLE };
    assert!(m.key(dn(VK_LWIN, 3000), f).mask);
}

#[test]
fn a_lost_esc_up_does_not_block_the_win_key() {
    let mut m = Machine::new();
    m.key(ctrl_esc(0), IDLE);
    m.posted(true);
    let f = Facts { acked: 1, ..IDLE };
    let v = m.key(dn(VK_LWIN, 60_000), f);
    assert_eq!((v.swallow, v.mask, v.mouse), (false, true, MouseHook::Arm));
}

#[test]
fn a_fresh_typing_key_while_a_refused_esc_is_held_goes_back_to_idle() {
    let mut m = Machine::new();
    m.key(ctrl_esc(0), IDLE);
    m.posted(false);
    assert_eq!(m.key(dn(A, 100), IDLE), Verdict::PASS);
    // Back in Idle: the late Esc up passes and there is no type-ahead.
    assert_eq!(m.key(up(VK_ESCAPE, 150), IDLE), Verdict::PASS);
    assert!(!m.is_opening());
    // A new Ctrl+Esc works as in Idle.
    let v = m.key(ctrl_esc(5000), Facts { acked: 1, ..IDLE });
    assert!(v.swallow);
}

#[test]
fn modifiers_and_repeats_do_not_end_esc_held() {
    let mut m = Machine::new();
    m.key(ctrl_esc(0), IDLE);
    m.posted(true);
    for k in [
        rep(VK_LCONTROL, 10),
        dn(VK_LMENU, 11),
        up(A, 12),
        rep(A, 13),
        up(VK_LMENU, 14),
    ] {
        assert_eq!(m.key(k, IDLE), Verdict::PASS, "{k:?}");
    }
    assert!(m.key(up(VK_ESCAPE, 20), IDLE).swallow);
    assert!(m.is_opening());
}

#[test]
fn a_new_press_that_idle_refuses_still_disarms_the_hook() {
    let off = Facts {
        active: false,
        ..IDLE
    };
    let cases = [
        (
            KeyIn {
                alt: true,
                ..dn(VK_LWIN, 5000)
            },
            IDLE,
            false,
        ),
        (dn(VK_LWIN, 5000), off, false),
        (
            KeyIn {
                shift: true,
                ..dn(VK_LWIN, 5000)
            },
            IDLE,
            true,
        ),
    ];
    for (k, f, mask) in cases {
        let mut m = Machine::new();
        assert_eq!(m.key(dn(VK_LWIN, 0), IDLE).mouse, MouseHook::Arm);
        let v = m.key(k, f);
        assert_eq!((v.mask, v.mouse), (mask, MouseHook::Disarm), "{k:?}");
        assert!(!m.is_opening());
        m.key(up(VK_LWIN, 5100), IDLE);
        assert_eq!(m.mouse(Mouse::Button, 6000, false), MouseHook::Disarm);
    }
}

#[test]
fn a_new_press_that_arms_again_keeps_the_hook() {
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    let v = m.key(dn(VK_LWIN, 5000), IDLE);
    assert_eq!(v.mouse, MouseHook::Arm, "Arm is idempotent for the caller");
}

#[test]
fn the_mouse_answers_disarm_in_every_state_but_an_armed_hold() {
    let mut m = Machine::new();
    assert_eq!(m.mouse(Mouse::Button, 0, true), MouseHook::Disarm, "Idle");
    m.key(dn(VK_LWIN, 10), IDLE);
    assert_eq!(m.mouse(Mouse::Button, 20, true), MouseHook::Keep);
    m.key(up(VK_LWIN, 30), IDLE);
    assert_eq!(m.mouse(Mouse::Button, 40, true), MouseHook::Disarm);
    let mut m = Machine::new();
    tap_win(&mut m, 100);
    assert_eq!(
        m.mouse(Mouse::Wheel, 50, true),
        MouseHook::Disarm,
        "Opening"
    );
    let mut m = Machine::new();
    m.key(ctrl_esc(0), IDLE);
    assert_eq!(m.mouse(Mouse::Wheel, 5, true), MouseHook::Disarm, "EscHeld");
}

#[test]
fn a_lost_win_up_while_idle_costs_no_press() {
    for vk in [VK_LWIN, VK_RWIN] {
        let mut m = Machine::new();
        // Ctrl+Win is an unarmed hold; its up is lost.
        let v = m.key(
            KeyIn {
                ctrl: true,
                ..dn(vk, 0)
            },
            IDLE,
        );
        assert!(v.mask);
        let v = m.key(dn(vk, 9000), IDLE);
        assert_eq!((v.mask, v.mouse), (true, MouseHook::Arm), "{vk:#x}");
        // Same with a passed Alt+Win.
        let mut m = Machine::new();
        m.key(
            KeyIn {
                alt: true,
                ..dn(vk, 0)
            },
            IDLE,
        );
        assert!(m.key(dn(vk, 9000), IDLE).mask, "{vk:#x}");
    }
}

#[test]
fn a_lost_up_of_an_armed_plain_tap_does_not_block_ctrl_esc() {
    let mut m = Machine::new();
    assert_eq!(m.key(dn(VK_LWIN, 0), IDLE).mouse, MouseHook::Arm);
    // The Win up was lost: the physical state says no Win key is down. Ctrl (wins_down 0) starts over and disarms.
    let v = m.key(
        KeyIn {
            ctrl: true,
            ..dn(VK_LCONTROL, 9000)
        },
        IDLE,
    );
    assert_eq!((v.swallow, v.mouse), (false, MouseHook::Disarm));
    let v = m.key(ctrl_esc(9100), IDLE);
    assert!(v.swallow);
    assert_eq!(v.post, open_cmd(1, Trigger::CtrlEsc));
    // The hook was also disarmed when Esc itself is the first key after the lost up.
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    let v = m.key(ctrl_esc(9000), IDLE);
    assert_eq!((v.swallow, v.mouse), (true, MouseHook::Disarm));
    assert_eq!(v.post, open_cmd(1, Trigger::CtrlEsc));
}

#[test]
fn a_lost_up_of_one_win_key_does_not_block_the_other_or_ctrl_esc() {
    // Ctrl+RWin is an unarmed hold; its up is lost. The caller reads the physical state: no Win key is down.
    let ctrl_rwin = KeyIn {
        ctrl: true,
        ..dn(VK_RWIN, 0)
    };
    let mut m = Machine::new();
    assert!(m.key(ctrl_rwin, IDLE).mask);
    let v = m.key(dn(VK_LWIN, 9000), IDLE);
    assert_eq!((v.mask, v.mouse), (true, MouseHook::Arm));
    let mut m = Machine::new();
    assert!(m.key(ctrl_rwin, IDLE).mask);
    assert!(m.key(ctrl_esc(9000), IDLE).swallow);
}

#[test]
fn the_other_win_key_after_a_lost_up_of_the_held_one_is_a_fresh_press() {
    for (held, other) in [(VK_LWIN, VK_RWIN), (VK_RWIN, VK_LWIN)] {
        let mut m = Machine::new();
        m.key(dn(held, 0), IDLE);
        // The held key's up is lost: the physical state says it is up.
        let v = m.key(dn(other, 20_000), IDLE);
        assert_eq!((v.mask, v.mouse), (true, MouseHook::Arm), "{other:#x}");
        let v = m.key(up(other, 20_050), IDLE);
        assert_eq!(v.post, open_cmd(1, Trigger::WinKey), "{other:#x}");
    }
}

#[test]
fn a_win_key_that_is_physically_down_blocks_a_press_and_ctrl_esc() {
    for wins_down in [1, 2, 3] {
        let mut m = Machine::new();
        let lwin = KeyIn {
            wins_down,
            ..dn(VK_LWIN, 0)
        };
        assert_eq!(m.key(lwin, IDLE), Verdict::PASS, "{wins_down}");
        let esc = KeyIn {
            wins_down,
            ..ctrl_esc(10)
        };
        assert_eq!(m.key(esc, IDLE), Verdict::PASS, "{wins_down}");
    }
}

#[test]
fn a_win_tap_with_the_panel_open_while_opening_closes_it() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    let v = m.key(dn(VK_LWIN, t + 100), OPEN);
    assert_eq!(v.ahead, Ahead::Drop);
    assert!(v.mask);
    let v = m.key(up(VK_LWIN, t + 150), OPEN);
    assert_eq!(v.post, Some(Cmd::Close { seq: 1 }));
    // With the panel not open yet, the same tap posts nothing.
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    m.key(dn(VK_LWIN, t + 100), IDLE);
    assert_eq!(m.key(up(VK_LWIN, t + 150), IDLE).post, None);
}

#[test]
fn a_ctrl_repeat_after_ctrl_esc_keeps_the_type_ahead() {
    let mut m = Machine::new();
    m.key(ctrl_esc(0), IDLE);
    m.posted(true);
    m.key(up(VK_ESCAPE, 40), IDLE);
    assert!(m.is_opening());
    assert!(m.key(dn(A, 60), IDLE).swallow);
    let v = m.key(rep(VK_LCONTROL, 500), IDLE);
    assert_eq!(
        v,
        Verdict::PASS,
        "a repeat of the pre-open Ctrl is nobody's business"
    );
    assert!(m.is_opening());
    let v = m.key(dn(B, 520), IDLE);
    assert_eq!((v.swallow, v.ahead), (true, Ahead::Hold));
}

#[test]
fn no_repeat_ever_drops_the_buffer() {
    for vk in [
        VK_LWIN,
        VK_RWIN,
        VK_LMENU,
        VK_RMENU,
        VK_LCONTROL,
        VK_CONTROL,
    ] {
        let mut m = Machine::new();
        let t = tap_win(&mut m, 0);
        m.key(dn(A, t + 5), IDLE);
        let v = m.key(
            KeyIn {
                alt: true,
                ctrl: true,
                ..rep(vk, t + 10)
            },
            IDLE,
        );
        assert_eq!(v, Verdict::PASS, "{vk:#x}");
        assert!(m.is_opening());
    }
}

#[test]
fn a_restarted_hook_thread_counts_on_from_the_last_number() {
    let mut m = Machine::with_seq(57);
    let f = Facts { acked: 57, ..IDLE };
    m.key(dn(VK_LWIN, 0), f);
    assert_eq!(
        m.key(up(VK_LWIN, 50), f).post,
        open_cmd(58, Trigger::WinKey)
    );
    // The number never becomes 0, whatever the counter does.
    let mut m = Machine::with_seq(u32::MAX);
    m.key(dn(VK_LWIN, 0), IDLE);
    assert_eq!(
        m.key(up(VK_LWIN, 50), IDLE).post,
        open_cmd(1, Trigger::WinKey)
    );
    assert_eq!(Machine::new().seq, Machine::with_seq(0).seq);
}
