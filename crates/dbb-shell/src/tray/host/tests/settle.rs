use crate::tray::host::steps::{
    check_when, needs_raise, raise_verdict, CheckWhen, RaiseLimiter, RebroadcastGate, Verdict,
    SETTLE_CHECKS_MS,
};

const OURS: isize = 0x10;
const EXPLORER: isize = 0x20;

#[test]
fn a_z_order_event_in_the_re_add_window_is_checked_at_once_and_otherwise_after_the_debounce() {
    let mut g = RebroadcastGate::default();
    assert_eq!(
        check_when(g.in_settle(0)),
        CheckWhen::Debounced,
        "no broadcast yet"
    );
    assert!(g.allow(1000));
    assert_eq!(check_when(g.in_settle(1010)), CheckWhen::Now);
    assert_eq!(
        check_when(g.in_settle(1000 + RebroadcastGate::SETTLE_MS)),
        CheckWhen::Debounced,
        "the window is over"
    );
}

#[test]
fn between_two_posts_our_window_is_raised_exactly_when_another_taskbar_is_found_first() {
    // The per-post check of the broadcast is `needs_raise` on what `FindWindow` returns.
    assert!(!needs_raise(OURS, OURS), "ours first: no raise");
    assert!(
        needs_raise(EXPLORER, OURS),
        "explorer's first: raise before the next post"
    );
    assert!(!needs_raise(0, OURS), "no taskbar window at all");
}

#[test]
fn a_check_that_finds_our_window_first_costs_the_raise_budget_nothing() {
    // Every foreground change makes a check; a burst of them (apps starting after a broadcast) used to use up the 20 raises
    // of the window, so the raise that mattered was refused and explorer won the z-order.
    let mut l = RaiseLimiter::default();
    for t in 0..(RaiseLimiter::MAX as u64 * 10) {
        assert_eq!(raise_verdict(OURS, OURS, false, &mut l, t), Verdict::Fine);
    }
    assert_eq!(
        raise_verdict(EXPLORER, OURS, false, &mut l, 100),
        Verdict::Raise,
        "the first needed raise after a burst of quiet checks"
    );
    assert_eq!(
        raise_verdict(0, OURS, false, &mut l, 101),
        Verdict::Fine,
        "no tray window at all: nothing to fix"
    );
}

#[test]
fn outside_the_re_add_window_a_fight_over_the_order_is_still_limited() {
    let mut l = RaiseLimiter::default();
    for t in 0..RaiseLimiter::MAX as u64 {
        assert_eq!(
            raise_verdict(EXPLORER, OURS, false, &mut l, t),
            Verdict::Raise
        );
    }
    assert_eq!(
        raise_verdict(EXPLORER, OURS, false, &mut l, 100),
        Verdict::Throttled
    );
}

#[test]
fn in_the_re_add_window_explorers_taskbar_is_never_left_above_ours_for_lack_of_budget() {
    // The limiter is spent (a fight just before the broadcast): the re-add window still raises.
    let mut l = RaiseLimiter::default();
    for t in 0..RaiseLimiter::MAX as u64 {
        l.allow(t);
    }
    assert!(!l.allow(50), "spent");
    assert_eq!(
        raise_verdict(EXPLORER, OURS, true, &mut l, 50),
        Verdict::Raise
    );
    // Raises in the window are not counted: the budget is the same after it.
    assert!(!l.allow(60), "still spent, not more");
}

#[test]
fn the_checks_cover_about_two_seconds_and_the_last_is_inside_the_window() {
    assert!(
        SETTLE_CHECKS_MS.windows(2).all(|w| w[0] < w[1]),
        "ascending"
    );
    assert_eq!(
        SETTLE_CHECKS_MS[0], 60,
        "the first look comes before apps have re-added much"
    );
    let last = u64::from(*SETTLE_CHECKS_MS.last().unwrap());
    assert!(last >= 2000, "the slow apps are covered: {last} ms");
    assert!(
        last < RebroadcastGate::SETTLE_MS,
        "the last check can still rebroadcast"
    );
}

#[test]
fn a_rebroadcast_is_allowed_only_inside_the_re_add_window_and_three_times_per_start() {
    let mut g = RebroadcastGate::default();
    assert!(!g.in_settle(0), "no broadcast yet");
    assert!(!g.retry(0), "nothing to retry before the first broadcast");
    assert!(g.allow(1000), "the start's broadcast");
    assert!(g.in_settle(1000 + 100));
    assert!(
        g.retry(1000 + 300),
        "explorer's window got above ours at 300 ms"
    );
    assert!(g.retry(1000 + 900), "the window opened again at the retry");
    assert!(g.retry(1000 + 1500));
    assert_eq!(g.retries(), 3);
    assert!(
        !g.retry(1000 + 1600),
        "three per start, however often explorer's window comes back"
    );
    assert!(
        g.in_settle(1000 + 1600),
        "the raise still goes unlimited in the window"
    );
    assert!(
        !g.in_settle(1000 + 1500 + RebroadcastGate::SETTLE_MS),
        "and the window ends"
    );
}

#[test]
fn a_late_check_does_not_rebroadcast_and_a_new_start_has_its_own_retries() {
    let mut g = RebroadcastGate::default();
    assert!(g.allow(0));
    assert!(
        !g.retry(RebroadcastGate::SETTLE_MS),
        "the apps had their time: a retry now would only repeat the broadcast"
    );
    // Explorer restarted much later: a new start, a new budget.
    let later = 60_000;
    assert!(g.allow(later));
    assert_eq!(g.retries(), 0);
    assert!(g.retry(later + 10));
    assert_eq!(g.retries(), 1);
}

#[test]
fn a_retry_blocks_the_next_start_for_the_usual_gap_so_a_flood_cannot_loop() {
    let mut g = RebroadcastGate::default();
    assert!(g.allow(0));
    assert!(g.retry(2000));
    assert!(
        !g.allow(2000 + RebroadcastGate::MIN_GAP_MS - 1),
        "the gap counts from the last broadcast, a retry included"
    );
    assert!(g.allow(2000 + RebroadcastGate::MIN_GAP_MS));
}
