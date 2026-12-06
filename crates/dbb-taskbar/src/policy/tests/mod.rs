mod tracker;

use super::*;

fn policy() -> Policy {
    Policy::new(Timings::default())
}

fn tracker(restore: bool) -> AutohideTracker {
    AutohideTracker::new(restore, Timings::default())
}

// ---- Policy: coalescing

#[test]
fn one_sweep_per_burst() {
    let mut p = policy();
    assert!(p.request_sweep());
    for _ in 0..50 {
        assert!(!p.request_sweep());
    }
    assert_eq!(p.begin_sweep(0), SweepGate::Run);
    assert!(!p.end_sweep());
    // pending cleared at the start: the next request posts again
    assert!(p.request_sweep());
}

#[test]
fn request_during_sweep_posts_a_new_one() {
    let mut p = policy();
    assert!(p.request_sweep());
    assert_eq!(p.begin_sweep(0), SweepGate::Run);
    assert!(p.request_sweep());
    assert!(!p.end_sweep());
}

#[test]
fn reentered_sweep_asks_for_a_rerun() {
    let mut p = policy();
    p.request_sweep();
    assert_eq!(p.begin_sweep(0), SweepGate::Run);
    assert_eq!(p.begin_sweep(0), SweepGate::Reentered);
    assert!(p.end_sweep());
    assert!(!p.end_sweep());
}

// ---- Policy: settle schedule

#[test]
fn settle_schedule_300_then_2000_then_nothing() {
    let mut p = policy();
    assert_eq!(p.note_hide(0).settle_delay_ms, 300);
    assert_eq!(p.on_settle_timer(), Some(2000));
    assert_eq!(p.on_settle_timer(), None);
    assert_eq!(p.on_settle_timer(), None);
}

#[test]
fn idle_policy_has_no_settle_timer() {
    let mut p = policy();
    assert_eq!(p.on_settle_timer(), None);
}

#[test]
fn new_hide_restarts_the_settle_schedule() {
    let mut p = policy();
    p.note_hide(0);
    assert_eq!(p.on_settle_timer(), Some(2000));
    assert_eq!(p.note_hide(400).settle_delay_ms, 300);
    assert_eq!(p.on_settle_timer(), Some(2000));
    assert_eq!(p.on_settle_timer(), None);
}

#[test]
fn arm_settle_without_hide_starts_the_schedule() {
    let mut p = policy();
    assert_eq!(p.arm_settle(), 300);
    assert_eq!(p.on_settle_timer(), Some(2000));
    assert_eq!(p.on_settle_timer(), None);
}

// ---- Policy: fight breaker

#[test]
fn eight_hides_in_a_window_are_fine_the_ninth_enters_backoff() {
    let mut p = policy();
    for i in 0..8 {
        assert_eq!(p.note_hide(i * 100).backoff, None, "hide {i}");
    }
    // 9th hide at 799 ms: all 9 inside 1000 ms
    let r = p.note_hide(799);
    assert_eq!(
        r.backoff,
        Some(BackoffEntry {
            hides: 9,
            delay_ms: 250
        })
    );
    assert!(p.in_backoff(799));
}

#[test]
fn grace_window_runs_from_the_write_and_reports_absorbed_hides_once() {
    let mut p = Policy::new(Timings::default());
    assert!(!p.in_grace(0));
    p.open_grace(1400); // the write returned at 1400
    assert!(p.in_grace(1400) && p.in_grace(1699));
    assert!(!p.in_grace(1700));
    assert_eq!(p.take_absorbed(1500), None);
    assert_eq!(p.note_absorbed(), 1);
    assert_eq!(p.note_absorbed(), 2);
    assert_eq!(p.take_absorbed(1500), None, "still inside the window");
    assert_eq!(p.take_absorbed(1700), Some(2));
    assert_eq!(p.take_absorbed(1800), None, "reported once");
    p.note_absorbed();
    p.open_grace(5000); // a new write starts a new count
    assert_eq!(p.take_absorbed(6000), None);
}

#[test]
fn layout_grace_opens_extends_and_is_capped() {
    let mut p = policy();
    p.extend_grace(1000);
    assert!(p.in_grace(1000) && p.in_grace(2499));
    assert!(!p.in_grace(2500));
    p.extend_grace(2000); // a later event pushes the end
    assert!(p.in_grace(3499) && !p.in_grace(3500));
    // a stream of events stops at 6000 ms after the first one (1000 + 6000)
    for t in (3000..7000).step_by(500) {
        p.extend_grace(t);
    }
    assert!(p.in_grace(6999) && !p.in_grace(7000));
    // the window is over: the next event starts a new run
    p.extend_grace(7000);
    assert!(p.in_grace(8499) && !p.in_grace(8500));
}

#[test]
fn layout_grace_never_shortens_the_autohide_grace() {
    let mut p = policy();
    p.open_grace(1000); // until 1300
    p.extend_grace(1100); // until 2600
    assert!(p.in_grace(2599));
    let mut p = policy();
    p.extend_grace(1000); // until 2500
    p.open_grace(1100); // a write: until 1400, the longer window stays
    assert!(p.in_grace(2499) && !p.in_grace(2500));
}

#[test]
fn reset_fight_clears_the_hides_and_the_backoff_level() {
    let mut p = policy();
    let mut now = 0;
    for _ in 0..2 {
        while p.note_hide(now).backoff.is_none() {}
        now += 100;
    }
    assert_eq!(p.backoff_level(), 2);
    assert!(p.in_backoff(now));
    p.reset_fight();
    assert_eq!(p.backoff_level(), 0);
    assert!(!p.in_backoff(now));
    // the next entry starts at the first delay again and needs a full set of hides
    for i in 0..8 {
        assert_eq!(p.note_hide(now + i).backoff, None);
    }
    assert_eq!(p.note_hide(now + 8).backoff.map(|b| b.delay_ms), Some(250));
}

#[test]
fn slow_hides_never_enter_backoff() {
    let mut p = policy();
    for i in 0..100 {
        // 9 hides never fit in 1000 ms at 200 ms spacing
        assert_eq!(p.note_hide(i * 200).backoff, None);
    }
}

#[test]
fn window_boundary_is_exclusive() {
    let mut p = policy();
    for _ in 0..8 {
        p.note_hide(0);
    }
    // exactly fight_window later the old hides are out
    assert_eq!(p.note_hide(1000).backoff, None);
}

#[test]
fn backoff_gates_sweeps_and_arms_one_timer() {
    let mut p = policy();
    for _ in 0..9 {
        p.note_hide(0);
    }
    assert!(p.request_sweep());
    assert_eq!(
        p.begin_sweep(10),
        SweepGate::BackOff {
            arm_timer_ms: Some(240)
        }
    );
    assert!(p.request_sweep());
    assert_eq!(p.begin_sweep(20), SweepGate::BackOff { arm_timer_ms: None });
    // expiry: next sweep runs
    assert!(p.request_sweep());
    assert_eq!(p.begin_sweep(250), SweepGate::Run);
    assert!(!p.in_backoff(250));
}

#[test]
fn backoff_doubles_up_to_the_cap() {
    let mut p = policy();
    let mut now = 0;
    let mut delays = Vec::new();
    for _ in 0..8 {
        let mut entry = None;
        while entry.is_none() {
            entry = p.note_hide(now).backoff;
        }
        let d = entry.map_or(0, |e| e.delay_ms);
        delays.push(d);
        now += d; // back-off over; stays well under the 10 s calm period
    }
    assert_eq!(delays, [250, 500, 1000, 2000, 4000, 8000, 8000, 8000]);
}

#[test]
fn calm_period_resets_the_level() {
    let mut p = policy();
    let mut now = 0;
    for _ in 0..2 {
        while p.note_hide(now).backoff.is_none() {}
        now += 1000;
    }
    assert_eq!(p.backoff_level(), 2);
    now += 10_000;
    // first hide after calm resets the level; next entry is 250 again
    let mut entry = None;
    while entry.is_none() {
        entry = p.note_hide(now).backoff;
    }
    assert_eq!(entry.map(|e| e.delay_ms), Some(250));
}

#[test]
fn less_than_calm_period_keeps_the_level() {
    let mut p = policy();
    let mut now = 0;
    while p.note_hide(now).backoff.is_none() {}
    now += 9_999;
    let mut entry = None;
    while entry.is_none() {
        entry = p.note_hide(now).backoff;
    }
    assert_eq!(entry.map(|e| e.delay_ms), Some(500));
}

// ---- Policy: focus rate limit

#[test]
fn focus_move_once_per_interval() {
    let mut p = policy();
    assert!(p.try_focus_move(5000));
    assert!(!p.try_focus_move(5000));
    assert!(!p.try_focus_move(5999));
    assert!(p.try_focus_move(6000));
    assert!(!p.try_focus_move(6001));
}

#[test]
fn reveal_focus_has_its_own_limit_once_per_interval() {
    let mut p = policy();
    assert!(p.try_focus_move(5000));
    assert!(
        p.try_reveal_focus(5000),
        "a sweep's focus move does not block a reveal"
    );
    assert!(!p.try_reveal_focus(5999));
    assert!(!p.try_focus_move(5500));
    assert!(p.try_reveal_focus(6000));
    assert!(!p.try_reveal_focus(6001));
}
