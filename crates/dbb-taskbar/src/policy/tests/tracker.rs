use super::*;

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
