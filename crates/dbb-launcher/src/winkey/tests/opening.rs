use super::*;

#[test]
fn opening_holds_keys_and_their_ups() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    for k in [
        dn(A, t + 10),
        dn(B, t + 20),
        up(A, t + 30),
        dn(SHIFT, t + 40),
        up(B, t + 50),
    ] {
        let v = m.key(k, IDLE);
        assert_eq!(
            v,
            Verdict {
                swallow: true,
                ahead: Ahead::Hold,
                ..Verdict::PASS
            },
            "{k:?}"
        );
    }
    assert!(m.is_opening());
}

#[test]
fn opening_holds_a_repeat_of_a_held_key() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    m.key(dn(A, t + 10), IDLE);
    let v = m.key(rep(A, t + 20), IDLE);
    assert_eq!((v.swallow, v.ahead), (true, Ahead::Hold));
}

#[test]
fn opening_passes_the_up_and_repeats_of_a_key_pressed_before_the_open() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    assert_eq!(m.key(rep(A, t + 10), IDLE), Verdict::PASS);
    assert_eq!(m.key(up(A, t + 20), IDLE), Verdict::PASS);
    // The up of the Win key itself, or of Ctrl after Ctrl+Esc, is such an up.
    assert_eq!(m.key(up(VK_CONTROL, t + 30), IDLE), Verdict::PASS);
    assert!(m.is_opening());
}

#[test]
fn opening_drops_the_buffer_on_a_win_alt_or_ctrl_down() {
    let downs = [
        dn(VK_LWIN, 0),
        dn(VK_RWIN, 0),
        dn(VK_LMENU, 0),
        dn(VK_MENU, 0),
        dn(VK_LCONTROL, 0),
        dn(VK_CONTROL, 0),
    ];
    for d in downs {
        let mut m = Machine::new();
        let t = tap_win(&mut m, 100);
        m.key(dn(A, t + 5), IDLE);
        let v = m.key(KeyIn { time: t + 10, ..d }, IDLE);
        assert_eq!(v.ahead, Ahead::Drop, "{d:?}");
        assert!(!m.is_opening());
        assert!(!v.swallow);
    }
    // A letter with Alt (or Ctrl) in its flags drops too.
    let mut m = Machine::new();
    let t = tap_win(&mut m, 100);
    let v = m.key(
        KeyIn {
            alt: true,
            ..dn(TAB, t + 5)
        },
        IDLE,
    );
    assert_eq!(v.ahead, Ahead::Drop);
}

#[test]
fn a_win_down_that_drops_the_buffer_is_then_handled_as_idle() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 100);
    m.key(dn(A, t + 5), IDLE);
    let v = m.key(dn(VK_RWIN, t + 10), Facts { acked: 1, ..IDLE });
    assert_eq!(
        v,
        Verdict {
            mask: true,
            tap: Tap::Down,
            mouse: MouseHook::Arm,
            ahead: Ahead::Drop,
            ..Verdict::PASS
        }
    );
    // Ctrl+Esc in the wait drops and toggles.
    let mut m = Machine::new();
    let t = tap_win(&mut m, 100);
    let v = m.key(
        ctrl_esc(t + 10),
        Facts {
            panel_open: true,
            acked: 1,
            ..IDLE
        },
    );
    assert_eq!(v.ahead, Ahead::Drop);
    assert_eq!(v.post, Some(Cmd::Close { seq: 1 }));
    assert!(v.swallow);
}

#[test]
fn the_32nd_held_event_asks_for_a_flush_after_appending_it() {
    let mut m = Machine::new();
    let mut buf = Buffer::new();
    let t = tap_win(&mut m, 0);
    for i in 0..31 {
        let k = dn(0x30 + (i % 10), t + 1 + i);
        let v = m.key(k, IDLE);
        assert_eq!((v.swallow, v.ahead), (true, Ahead::Hold), "event {i}");
        assert!(buf.push(k));
    }
    let k = dn(A, t + 40);
    let v = m.key(k, IDLE);
    assert_eq!((v.swallow, v.ahead), (true, Ahead::Flush));
    assert!(buf.push(k));
    assert_eq!(buf.take().len(), 32);
    assert!(!m.is_opening());
    // The next key is nobody's business.
    assert_eq!(m.key(dn(B, t + 50), IDLE), Verdict::PASS);
}

#[test]
fn a_key_after_the_wait_ran_out_is_held_and_flushed_in_order() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    m.key(dn(A, t + 10), IDLE);
    let v = m.key(dn(B, t + TYPEAHEAD_MS), IDLE);
    assert_eq!((v.swallow, v.ahead), (true, Ahead::Flush));
    assert!(!m.is_opening());
}

#[test]
fn the_timer_flushes_and_goes_idle() {
    let mut m = Machine::new();
    assert_eq!(m.timer(), Ahead::Keep, "no timer outside Opening");
    let t = tap_win(&mut m, 0);
    m.key(dn(A, t + 10), IDLE);
    assert_eq!(m.timer(), Ahead::Flush);
    assert!(!m.is_opening());
    assert_eq!(m.timer(), Ahead::Keep);
    // The up of the flushed key now passes: it follows the replay.
    assert_eq!(m.key(up(A, t + 700), IDLE), Verdict::PASS);
}
