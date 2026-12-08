use super::*;

#[test]
fn ctrl_esc_swallows_exactly_its_down_and_up() {
    let mut m = Machine::new();
    let v = m.key(ctrl_esc(0), IDLE);
    assert_eq!(
        v,
        Verdict {
            swallow: true,
            post: open_cmd(1, Trigger::CtrlEsc),
            ..Verdict::PASS
        }
    );
    m.posted(true);
    assert!(!m.is_opening(), "Opening starts with the Esc up");
    // Other events pass while Esc is down: the Ctrl up, a Ctrl repeat, a Ctrl down.
    assert_eq!(m.key(up(VK_CONTROL, 10), IDLE), Verdict::PASS);
    assert_eq!(m.key(rep(VK_LCONTROL, 12), IDLE), Verdict::PASS);
    assert_eq!(m.key(dn(VK_LCONTROL, 15), IDLE), Verdict::PASS);
    let v = m.key(up(VK_ESCAPE, 20), IDLE);
    assert_eq!(
        v,
        Verdict {
            swallow: true,
            ..Verdict::PASS
        }
    );
    assert!(m.is_opening());
}

#[test]
fn ctrl_esc_with_the_panel_open_closes_and_the_up_goes_idle() {
    let mut m = Machine::new();
    let v = m.key(ctrl_esc(0), OPEN);
    assert_eq!(
        v,
        Verdict {
            swallow: true,
            post: Some(Cmd::Close { seq: 0 }),
            ..Verdict::PASS
        }
    );
    m.posted(true);
    assert!(m.key(up(VK_ESCAPE, 10), OPEN).swallow);
    assert!(!m.is_opening());
}

#[test]
fn ctrl_esc_swallows_its_repeats_and_a_failed_post_opens_no_buffer() {
    let mut m = Machine::new();
    m.key(ctrl_esc(0), IDLE);
    m.posted(false);
    let rep_esc = KeyIn {
        ctrl: true,
        ..rep(VK_ESCAPE, 500)
    };
    assert!(m.key(rep_esc, IDLE).swallow);
    assert!(m.key(up(VK_ESCAPE, 600), IDLE).swallow);
    assert!(!m.is_opening());
}

#[test]
fn esc_that_is_not_plain_ctrl_esc_passes() {
    let passing = [
        KeyIn {
            ctrl: true,
            shift: true,
            ..dn(VK_ESCAPE, 0)
        }, // Ctrl+Shift+Esc: Task Manager
        KeyIn {
            ctrl: true,
            alt: true,
            ..dn(VK_ESCAPE, 0)
        },
        dn(VK_ESCAPE, 0),
        KeyIn {
            ctrl: true,
            ..rep(VK_ESCAPE, 0)
        },
        KeyIn {
            ctrl: true,
            up: true,
            ..dn(VK_ESCAPE, 0)
        },
    ];
    for k in passing {
        let mut m = Machine::new();
        assert_eq!(m.key(k, IDLE), Verdict::PASS, "{k:?}");
        assert_eq!(
            m.key(up(VK_ESCAPE, 10), IDLE),
            Verdict::PASS,
            "the up passes too"
        );
    }
    let mut m = Machine::new();
    assert_eq!(
        m.key(
            ctrl_esc(0),
            Facts {
                active: false,
                ..IDLE
            }
        ),
        Verdict::PASS
    );
    // Win held (Ctrl+Win passed on, then Esc).
    let mut m = Machine::new();
    m.key(
        KeyIn {
            ctrl: true,
            ..dn(VK_LWIN, 0)
        },
        IDLE,
    );
    let held_win = KeyIn {
        wins_down: 1,
        ..ctrl_esc(10)
    };
    assert_eq!(m.key(held_win, IDLE), Verdict::PASS);
}

#[test]
fn the_first_key_typed_before_the_esc_up_goes_to_the_panel() {
    let mut m = Machine::new();
    m.key(ctrl_esc(0), IDLE);
    m.posted(true);
    // Esc roll-over: the letter comes before the Esc up, after the Ctrl up.
    let v = m.key(dn(A, 30), IDLE);
    assert_eq!((v.swallow, v.ahead), (true, Ahead::Hold));
    assert!(m.is_opening());
    assert_eq!(
        m.key(up(VK_ESCAPE, 40), IDLE),
        Verdict::PASS,
        "Esc's down is held by nobody"
    );
    assert!(m.key(up(A, 50), IDLE).swallow);
    assert_eq!(m.timer(), Ahead::Flush);
    // With Ctrl still down it is a shortcut, not typing: nothing is held.
    let mut m = Machine::new();
    m.key(ctrl_esc(0), IDLE);
    m.posted(true);
    let ctrl_a = KeyIn {
        ctrl: true,
        ..dn(A, 30)
    };
    let v = m.key(ctrl_a, IDLE);
    assert_eq!((v.swallow, v.ahead), (false, Ahead::Drop));
    assert!(!m.is_opening());
}

#[test]
fn a_new_esc_press_after_a_lost_up_starts_over() {
    let mut m = Machine::new();
    m.key(ctrl_esc(0), IDLE);
    m.posted(true);
    let v = m.key(ctrl_esc(5000), Facts { acked: 1, ..IDLE });
    assert_eq!(v.post, open_cmd(2, Trigger::CtrlEsc));
}
