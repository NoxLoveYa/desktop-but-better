use std::time::{Duration, Instant};

use super::*;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn a_lone_change_waits_the_quiet_period() {
    let mut s = Settle::default();
    assert_eq!(s.changed(Instant::now()), SETTLE_MS);
}

#[test]
fn changes_in_quick_succession_each_wait_the_full_quiet_period_at_first() {
    let t0 = Instant::now();
    let mut s = Settle::default();
    assert_eq!(s.changed(t0), 200);
    assert_eq!(s.changed(t0 + ms(100)), 200);
    assert_eq!(s.changed(t0 + ms(500)), 200);
}

#[test]
fn a_steady_stream_of_changes_cannot_push_the_listing_past_the_maximum_wait() {
    let t0 = Instant::now();
    let mut s = Settle::default();
    // A download writes every 50 ms. The timer fires at the last restart plus its delay; it must never be later than
    // `MAX_WAIT_MS` after the first change.
    let mut latest_fire = Duration::ZERO;
    for step in 0..40u64 {
        let at = ms(step * 50);
        if at >= ms(u64::from(MAX_WAIT_MS)) {
            break; // the timer fired by now
        }
        let delay = s.changed(t0 + at);
        latest_fire = latest_fire.max(at + ms(u64::from(delay)));
    }
    assert_eq!(latest_fire, ms(u64::from(MAX_WAIT_MS)));
}

#[test]
fn the_delay_shrinks_to_what_is_left_and_never_reaches_zero() {
    let t0 = Instant::now();
    let mut s = Settle::default();
    s.changed(t0);
    assert_eq!(s.changed(t0 + ms(900)), 100);
    assert_eq!(s.changed(t0 + ms(990)), 10);
    assert_eq!(s.changed(t0 + ms(1000)), 1);
    assert_eq!(s.changed(t0 + ms(5000)), 1, "overdue: fire at once");
}

#[test]
fn after_the_listing_the_next_change_starts_a_new_burst() {
    let t0 = Instant::now();
    let mut s = Settle::default();
    s.changed(t0);
    assert_eq!(s.changed(t0 + ms(950)), 50);
    s.clear();
    assert_eq!(s.changed(t0 + ms(960)), SETTLE_MS);
}
