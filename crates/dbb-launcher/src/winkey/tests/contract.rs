//! The `KeyIn` contract, AltGr, the Win modifiers and the numbered flush.

use super::*;

const Q: u32 = 0x51;
const SCAN_LCTRL: u32 = 0x1D;

fn fake_ctrl(up: bool, time: u32) -> KeyIn {
    KeyIn {
        up,
        scan: 0x21D,
        ..dn(VK_LCONTROL, time)
    }
}

fn altgr(k: KeyIn) -> KeyIn {
    KeyIn {
        alt: true,
        ctrl: true,
        ..k
    }
}

fn held(v: Verdict) -> bool {
    v.swallow && v.ahead == Ahead::Hold
}

#[test]
fn ctrl_win_and_shift_win_are_masked_without_a_panel_or_a_mouse_hook() {
    for k in [
        KeyIn {
            ctrl: true,
            ..dn(VK_LWIN, 0)
        },
        KeyIn {
            shift: true,
            ..dn(VK_LWIN, 0)
        },
    ] {
        let mut m = Machine::new();
        assert_eq!(
            m.key(k, IDLE),
            Verdict {
                mask: true,
                tap: Tap::Down,
                ..Verdict::PASS
            },
            "{k:?}: no mask-less Start, no armed mouse hook"
        );
        assert_eq!(
            m.key(up(VK_LWIN, 50), IDLE),
            Verdict {
                tap: Tap::Up,
                mouse: MouseHook::Disarm,
                ..Verdict::PASS
            }
        );
        assert!(!m.is_opening());
    }
}

#[test]
fn alt_win_stays_windows() {
    let mut m = Machine::new();
    let k = KeyIn {
        alt: true,
        ..dn(VK_RWIN, 0)
    };
    assert_eq!(m.key(k, IDLE), Verdict::PASS);
}

#[test]
fn a_win_up_after_active_went_false_opens_nothing() {
    let mut m = Machine::new();
    assert!(m.key(dn(VK_LWIN, 0), IDLE).mask);
    let off = Facts {
        active: false,
        ..IDLE
    };
    let v = m.key(up(VK_LWIN, 50), off);
    assert_eq!(
        v,
        Verdict {
            tap: Tap::Up, // the mask that waited for this up is still owed
            mouse: MouseHook::Disarm,
            ..Verdict::PASS
        }
    );
    assert!(!m.is_opening());
    // Not even a Close.
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), OPEN);
    let off_open = Facts {
        active: false,
        ..OPEN
    };
    assert_eq!(m.key(up(VK_LWIN, 50), off_open).post, None);
}

#[test]
fn a_win_tap_while_opening_posts_no_second_open() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 100);
    let f = Facts { acked: 1, ..IDLE }; // acked, but the panel is not shown yet
    let v = m.key(dn(VK_RWIN, t + 100), f);
    assert_eq!((v.ahead, v.mask), (Ahead::Drop, true));
    let v = m.key(up(VK_RWIN, t + 150), f);
    assert_eq!(v.post, None);
    assert_eq!(v.mouse, MouseHook::Disarm);
    assert!(!m.is_opening());
    // Once the panel shows, a clean tap closes it.
    let shown = Facts {
        panel_open: true,
        ..f
    };
    m.key(dn(VK_RWIN, t + 900), shown);
    assert_eq!(
        m.key(up(VK_RWIN, t + 950), shown).post,
        Some(Cmd::Close { seq: 1 })
    );
}

#[test]
fn a_numbered_flush_replays_only_its_own_open() {
    let mut m = Machine::new();
    assert_eq!(m.flush(1), Ahead::Keep, "no flush outside Opening");
    let t = tap_win(&mut m, 0);
    m.key(dn(A, t + 5), IDLE);
    assert_eq!(m.flush(1), Ahead::Flush);
    assert!(!m.is_opening());
    assert_eq!(m.flush(1), Ahead::Keep);
    // A second open: the first one's late flush is ignored, the second one's is not.
    let f = Facts { acked: 1, ..IDLE };
    m.key(dn(VK_RWIN, t + 2000), f);
    assert!(m.key(up(VK_RWIN, t + 2050), f).post.is_some());
    m.posted(true);
    m.key(dn(B, t + 2100), f);
    assert_eq!(m.flush(1), Ahead::Keep);
    assert!(m.is_opening());
    assert_eq!(m.flush(2), Ahead::Flush);
    assert!(!m.is_opening());
}

#[test]
fn the_timer_still_flushes_whatever_the_number() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    m.key(dn(A, t + 5), IDLE);
    assert_eq!(m.timer(), Ahead::Flush);
}

#[test]
fn altgr_is_typing_and_is_held_with_its_fake_ctrl() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    let keys = [
        fake_ctrl(false, t + 10),
        altgr(dn(VK_RMENU, t + 11)),
        altgr(dn(Q, t + 20)),
        altgr(rep(VK_RMENU, t + 25)),
        altgr(up(Q, t + 30)),
        up(VK_RMENU, t + 40),
        fake_ctrl(true, t + 41),
    ];
    for k in keys {
        assert!(held(m.key(k, IDLE)), "{k:?}");
    }
    assert!(m.is_opening());
    // The set is empty again: a Ctrl+letter now ends the wait.
    let k = KeyIn {
        ctrl: true,
        ..dn(Q, t + 60)
    };
    assert_eq!(m.key(k, IDLE).ahead, Ahead::Drop);
}

#[test]
fn a_right_alt_without_the_fake_ctrl_is_a_plain_alt() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    m.key(dn(A, t + 5), IDLE);
    let v = m.key(dn(VK_RMENU, t + 10), IDLE);
    assert_eq!(v.ahead, Ahead::Drop);
    assert!(!v.swallow && !m.is_opening());
}

#[test]
fn a_real_ctrl_or_alt_while_altgr_is_held_still_ends_the_wait() {
    for k in [
        KeyIn {
            scan: SCAN_LCTRL,
            ..altgr(dn(VK_LCONTROL, 0))
        },
        altgr(dn(VK_RCONTROL, 0)),
        altgr(dn(VK_LMENU, 0)),
        altgr(dn(VK_LWIN, 0)),
    ] {
        let mut m = Machine::new();
        let t = tap_win(&mut m, 100);
        assert!(held(m.key(fake_ctrl(false, t + 5), IDLE)));
        assert!(held(m.key(altgr(dn(VK_RMENU, t + 6)), IDLE)));
        let v = m.key(KeyIn { time: t + 10, ..k }, IDLE);
        assert_eq!(v.ahead, Ahead::Drop, "{k:?}");
        assert!(!m.is_opening());
    }
}

#[test]
fn shift_is_typing_whatever_its_flags() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    let k = KeyIn {
        shift: true,
        ..dn(Q, t + 10)
    };
    assert!(held(m.key(k, IDLE)));
}

#[test]
fn a_fresh_win_down_is_masked_whatever_the_machine_believed() {
    // The contract's repeat: the physical state before the event. After a lost up the key is physically up, so the next
    // press has `repeat == false` and is a fresh press in every state.
    let mut m = Machine::new();
    m.key(dn(VK_LWIN, 0), IDLE);
    let v = m.key(dn(VK_LWIN, 7000), IDLE);
    assert_eq!((v.mask, v.mouse), (true, MouseHook::Arm));
    // A repeat is a key still held: not a press.
    assert_eq!(m.key(rep(VK_LWIN, 7500), IDLE), Verdict::PASS);
    assert!(m.key(up(VK_LWIN, 7600), IDLE).post.is_some());
}
