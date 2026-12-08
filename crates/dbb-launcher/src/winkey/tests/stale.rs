use super::*;

#[test]
fn an_unanswered_open_makes_the_next_press_windows_and_a_later_ack_clears_it() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 1000);
    m.timer();
    // Press 2 at 301 ms after the Open: no mask, no Open, nothing armed.
    assert_eq!(m.key(dn(VK_LWIN, t + 301), IDLE), Verdict::PASS);
    assert_eq!(m.key(up(VK_LWIN, t + 350), IDLE), Verdict::PASS);
    // Still stale at press 3 while the ack is still the old one.
    assert_eq!(m.key(dn(VK_LWIN, t + 900), IDLE), Verdict::PASS);
    m.key(up(VK_LWIN, t + 950), IDLE);
    // The UI takes number 1 late: ours again.
    let v = m.key(dn(VK_LWIN, t + 2000), Facts { acked: 1, ..IDLE });
    assert_eq!((v.mask, v.mouse), (true, MouseHook::Arm));
}

#[test]
fn an_open_acked_in_time_is_never_stale_and_300ms_exactly_is_not_stale() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    m.timer();
    assert!(
        m.key(dn(VK_LWIN, t + 5000), Facts { acked: 1, ..IDLE })
            .mask
    );
    m.key(up(VK_LWIN, t + 5001), Facts { acked: 1, ..IDLE });
    m.posted(true);
    m.timer();
    // The second Open (t = 5001) is judged at exactly 300 ms: still fine.
    assert!(
        m.key(dn(VK_RWIN, t + 5301), Facts { acked: 1, ..IDLE })
            .mask
    );
}

#[test]
fn an_ack_that_was_already_there_does_not_clear_stale() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    m.timer();
    let old = Facts { acked: 0, ..IDLE };
    assert_eq!(m.key(dn(VK_LWIN, t + 400), old), Verdict::PASS);
    m.key(up(VK_LWIN, t + 450), old);
    assert_eq!(m.key(dn(VK_RWIN, t + 900), old), Verdict::PASS);
    m.key(up(VK_RWIN, t + 950), old);
    assert!(
        m.key(dn(VK_RWIN, t + 1200), Facts { acked: 9, ..IDLE })
            .mask,
        "any other ack clears it"
    );
}

#[test]
fn ctrl_esc_is_windows_while_stale() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, 0);
    m.timer();
    assert_eq!(m.key(ctrl_esc(t + 400), IDLE), Verdict::PASS);
    let v = m.key(ctrl_esc(t + 800), Facts { acked: 1, ..IDLE });
    assert!(v.swallow, "a later ack clears it");
}

#[test]
fn stale_survives_the_clock_wrapping() {
    let mut m = Machine::new();
    let t = tap_win(&mut m, u32::MAX - 100);
    m.timer();
    let now = t.wrapping_add(301);
    assert_eq!(m.key(dn(VK_LWIN, now), IDLE), Verdict::PASS);
}
