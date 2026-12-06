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

// ---- AutohideTracker

#[test]
fn first_read_adopts_nothing() {
    for (restore, current) in [(false, false), (false, true), (true, true), (true, false)] {
        let mut a = tracker(restore);
        let o = a.observe(current, 0);
        assert_eq!(o.adopted, None);
        assert_eq!(o.timer, ReassertTimer::Unchanged);
        assert_eq!(a.restore_autohide(), restore);
        assert_eq!(a.cached(), Some(current));
    }
}

#[test]
fn read_equal_to_token_adopts_nothing() {
    let mut a = tracker(true);
    a.observe(true, 0);
    let o = a.observe(true, 10);
    assert_eq!(o.adopted, None);
    assert_eq!(o.timer, ReassertTimer::Unchanged);
}

#[test]
fn external_off_adopts_off_and_arms_reassert() {
    let mut a = tracker(true);
    a.observe(true, 0);
    let o = a.observe(false, 100);
    assert_eq!(o.adopted, Some(false));
    assert_eq!(o.timer, ReassertTimer::Arm(3000));
    assert!(!a.restore_autohide());
    assert_eq!(a.write_gate(100), WriteGate::Reassert { retry_in_ms: 3000 });
    assert_eq!(a.write_gate(3099), WriteGate::Reassert { retry_in_ms: 1 });
    assert_eq!(a.write_gate(3100), WriteGate::Allowed);
}

#[test]
fn external_on_within_delay_adopts_on_and_cancels() {
    let mut a = tracker(true);
    a.observe(true, 0);
    a.observe(false, 100);
    let o = a.observe(true, 1000);
    assert_eq!(o.adopted, Some(true));
    assert_eq!(o.timer, ReassertTimer::Cancel);
    assert!(a.restore_autohide());
    assert_eq!(a.write_gate(1000), WriteGate::NotNeeded);
}

#[test]
fn external_off_equal_to_restore_still_arms_reassert() {
    // restore off, our write landed (token on), user turns it off: nothing to adopt, delay still applies
    let mut a = tracker(false);
    a.observe(false, 0);
    a.note_write(10);
    assert_eq!(a.observe(true, 310).write, Some(WriteOutcome::Confirmed));
    let o = a.observe(false, 5000);
    assert_eq!(o.adopted, None);
    assert_eq!(o.timer, ReassertTimer::Arm(3000));
}

#[test]
fn stale_off_after_own_write_changes_nothing() {
    let mut a = tracker(false);
    a.observe(false, 0);
    assert_eq!(a.write_gate(0), WriteGate::Allowed);
    a.note_write(0);
    assert_eq!(a.cached(), Some(true));
    assert_eq!(a.write_gate(1), WriteGate::NotNeeded);
    let o = a.observe(false, 300);
    assert_eq!(o.adopted, None);
    assert_eq!(o.timer, ReassertTimer::Unchanged);
    assert_eq!(
        o.write,
        Some(WriteOutcome::Unconfirmed {
            attempts: 1,
            capped: false
        })
    );
    assert!(!a.restore_autohide());
    // the write lands late: still not a user change
    let o = a.observe(true, 3000);
    assert_eq!(o.adopted, None);
    assert_eq!(o.timer, ReassertTimer::Unchanged);
    assert!(!a.restore_autohide());
    assert_eq!(a.unconfirmed_writes(), 0);
}

#[test]
fn user_change_after_landing_is_adopted_again() {
    let mut a = tracker(false);
    a.observe(false, 0);
    a.note_write(0);
    a.observe(true, 300);
    // user flips on -> off -> on later: now ordinary external changes
    assert_eq!(a.observe(false, 5000).timer, ReassertTimer::Arm(3000));
    let o = a.observe(true, 6000);
    assert_eq!(o.adopted, Some(true));
    assert!(a.restore_autohide());
}

#[test]
fn write_rate_limit() {
    let mut a = tracker(false);
    a.observe(false, 0);
    a.note_write(1000);
    a.observe(false, 1300); // unconfirmed, cache off again
    assert_eq!(
        a.write_gate(1300),
        WriteGate::RateLimited { retry_in_ms: 1700 }
    );
    assert_eq!(
        a.write_gate(2999),
        WriteGate::RateLimited { retry_in_ms: 1 }
    );
    assert_eq!(a.write_gate(3000), WriteGate::Allowed);
}

#[test]
fn attempt_cap_after_three_unconfirmed_writes() {
    let mut a = tracker(false);
    a.observe(false, 0);
    let mut now = 0;
    for n in 1..=3u32 {
        assert_eq!(a.write_gate(now), WriteGate::Allowed, "write {n}");
        a.note_write(now);
        assert!(a.confirm_pending());
        let o = a.observe(false, now + 300);
        assert_eq!(
            o.write,
            Some(WriteOutcome::Unconfirmed {
                attempts: n,
                capped: n == 3
            })
        );
        assert!(!a.confirm_pending());
        now += 2000;
    }
    assert_eq!(a.write_gate(now), WriteGate::CapReached);
    assert_eq!(a.write_gate(now + 100_000), WriteGate::CapReached);
}

#[test]
fn confirmed_write_resets_the_count() {
    let mut a = tracker(false);
    a.observe(false, 0);
    for i in 0..2 {
        a.note_write(i * 2000);
        a.observe(false, i * 2000 + 300);
    }
    assert_eq!(a.unconfirmed_writes(), 2);
    a.note_write(4000);
    assert_eq!(a.observe(true, 4300).write, Some(WriteOutcome::Confirmed));
    assert_eq!(a.unconfirmed_writes(), 0);
}

#[test]
fn explorer_restart_resets_cache_and_cap_but_not_the_rate_limit() {
    let mut a = tracker(false);
    a.observe(false, 0);
    for i in 0..3 {
        a.note_write(i * 2000);
        a.observe(false, i * 2000 + 300);
    }
    assert_eq!(a.write_gate(10_000), WriteGate::CapReached);
    a.explorer_restarted();
    assert_eq!(a.cached(), None);
    assert_eq!(a.write_gate(10_000), WriteGate::Unknown);
    a.observe(false, 10_000);
    assert_eq!(a.write_gate(10_000), WriteGate::Allowed);
    assert_eq!(
        a.write_gate(4_100),
        WriteGate::RateLimited { retry_in_ms: 1900 }
    );
}

#[test]
fn unknown_cache_asks_for_a_check() {
    assert_eq!(tracker(false).write_gate(0), WriteGate::Unknown);
}

// ---- The self-write invariant (6.7 step 4), generated sequences

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

/// No user action at all: only our writes and reads, with reads that are stale for a random number of checks, or
/// forever (a policy that blocks the write). `restore_autohide` must never change and nothing is adopted.
#[test]
fn self_write_never_changes_restore_over_generated_sequences() {
    for seed in 0..300u64 {
        let mut rng = Lcg(seed + 1);
        let blocked = rng.next().is_multiple_of(4);
        let mut a = tracker(false);
        let mut world = false; // what a read returns once landed
        let mut lands_in: Option<u32> = None;
        let mut now = 0u64;
        for step in 0..200 {
            now += rng.next() % 1500;
            if rng.next().is_multiple_of(2) {
                // sweep: write when allowed
                match a.write_gate(now) {
                    WriteGate::Unknown => {
                        let o = a.observe(world, now);
                        assert_eq!(o.adopted, None, "seed {seed} step {step}");
                    }
                    WriteGate::Allowed => {
                        a.note_write(now);
                        if !blocked && !world {
                            lands_in = Some((rng.next() % 4) as u32);
                        }
                    }
                    _ => {}
                }
            } else {
                if let Some(n) = lands_in {
                    if n == 0 {
                        world = true;
                        lands_in = None;
                    } else {
                        lands_in = Some(n - 1);
                    }
                }
                let o = a.observe(world, now);
                assert_eq!(o.adopted, None, "seed {seed} step {step}");
                assert_eq!(o.timer, ReassertTimer::Unchanged, "seed {seed} step {step}");
            }
            assert!(!a.restore_autohide(), "seed {seed} step {step}");
        }
    }
}

/// With user actions mixed in, restore always equals the last value the user set (the user's changes are the only
/// way it moves), as long as the user changes are read before our next write lands.
#[test]
fn restore_follows_user_changes_when_no_write_is_in_flight() {
    for seed in 0..300u64 {
        let mut rng = Lcg(seed + 1000);
        let mut a = tracker(true);
        let mut world = true;
        a.observe(world, 0);
        let mut now = 0u64;
        for step in 0..100 {
            now += 1 + rng.next() % 5000;
            world = rng.next().is_multiple_of(2);
            let before = a.cached();
            let o = a.observe(world, now);
            if before != Some(world) {
                assert_eq!(a.restore_autohide(), world, "seed {seed} step {step}");
                assert_eq!(
                    o.timer == ReassertTimer::Cancel,
                    world,
                    "seed {seed} step {step}"
                );
            } else {
                assert_eq!(o.adopted, None);
            }
        }
    }
}
