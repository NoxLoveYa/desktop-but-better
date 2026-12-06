//! The interval that follows the quiet spell: one test per case of the design (pure, the setter is a log).

use std::sync::{Arc, Mutex};

use super::*;

const MS: i64 = 10_000;
const FAST: i64 = MS;
const SLOW: i64 = 100 * MS;

type Log = Arc<Mutex<Vec<String>>>;

/// A pace on a switch whose setter, and the test's own "check" markers, write into one log.
fn pace() -> (Pace<&'static str>, Arc<IntervalSwitch>, Log) {
    let log: Log = Arc::default();
    let switch = Arc::new(IntervalSwitch::new(FAST, SLOW));
    let sink = log.clone();
    switch.attach(Box::new(move |interval| {
        let name = if interval == SLOW { "slow" } else { "fast" };
        sink.lock().unwrap().push(name.into());
        true
    }));
    (Pace::new(Some(switch.clone())), switch, log)
}

fn events(log: &Log) -> Vec<String> {
    log.lock().unwrap().clone()
}

/// A "same pixels" verdict at `at` ms: the interval goes slow and the timer is armed for the 100 ms of the spell.
#[test]
fn a_same_verdict_goes_slow_and_arms_the_timer_for_the_end_of_the_spell() {
    let (mut pace, switch, log) = pace();
    pace.begin();
    assert_eq!(pace.on_same(1_100 * MS, 1_000 * MS), Some(100 * MS));
    assert!(switch.is_slow());
    assert_eq!(events(&log), ["slow"]);
    // A second verdict in the same spell changes nothing and arms nothing.
    assert_eq!(pace.on_same(1_100 * MS, 1_001 * MS), None);
    assert_eq!(events(&log), ["slow"]);
}

/// The deadline: the interval is fast again before the caller checks the kept frame, and a "same" verdict on it goes slow
/// for the next spell.
#[test]
fn the_deadline_restores_fast_before_the_check_of_the_kept_frame() {
    let (mut pace, switch, log) = pace();
    pace.begin();
    pace.on_same(1_100 * MS, 1_000 * MS);
    // A frame inside the spell is kept (the timer is armed already for its end).
    assert_eq!(pace.on_skip("kept", 1_100 * MS, 1_030 * MS), None);
    assert_eq!(pace.on_deadline(1_100 * MS), Due::Check("kept"));
    log.lock().unwrap().push("check".into());
    assert_eq!(events(&log), ["slow", "fast", "check"]);
    assert!(!switch.is_slow());
    // The check says "same" again: the next spell is slow, with the timer armed again.
    pace.begin();
    assert_eq!(pace.on_same(1_200 * MS, 1_100 * MS), Some(100 * MS));
    assert_eq!(events(&log), ["slow", "fast", "check", "slow"]);
}

/// Nothing changed during the spell: no frame is kept, the deadline finds nothing to check and the interval stays fast,
/// so the first change after the silence arrives at once.
#[test]
fn silence_leaves_the_interval_fast() {
    let (mut pace, switch, log) = pace();
    pace.begin();
    pace.on_same(1_100 * MS, 1_000 * MS);
    assert!(switch.is_slow());
    assert_eq!(pace.on_deadline(1_100 * MS), Due::Elapsed);
    assert!(!switch.is_slow());
    assert_eq!(events(&log), ["slow", "fast"]);
    // No timer is armed any more: a late or stale callback does nothing and sets nothing.
    assert_eq!(pace.on_deadline(1_300 * MS), Due::Nothing);
    assert_eq!(events(&log), ["slow", "fast"]);
}

#[test]
fn an_early_callback_changes_nothing() {
    let (mut pace, switch, log) = pace();
    pace.begin();
    pace.on_same(1_100 * MS, 1_000 * MS);
    assert_eq!(pace.on_deadline(1_060 * MS), Due::Wait(40 * MS));
    assert!(switch.is_slow(), "the spell is not over");
    assert_eq!(events(&log), ["slow"]);
}

/// A check that says "changed" is fast at once, whatever the interval was.
#[test]
fn a_changed_verdict_is_fast_at_once() {
    let (mut pace, switch, log) = pace();
    pace.begin();
    pace.on_same(1_100 * MS, 1_000 * MS);
    // A frame at the end of the spell is checked on its own and differs.
    assert!(pace.on_frame(), "the timer is disarmed");
    pace.on_changed();
    assert!(!switch.is_slow());
    assert_eq!(events(&log), ["slow", "fast"]);
    pace.on_changed();
    assert_eq!(events(&log), ["slow", "fast"], "idempotent");
}

/// A resume, a dropped frame or a new region (a kick) is fast at once, and the check that was running meanwhile cannot
/// make it slow again.
#[test]
fn a_kick_is_fast_at_once_and_the_check_in_hand_cannot_make_it_slow() {
    let (mut pace, switch, log) = pace();
    pace.begin();
    pace.on_same(1_100 * MS, 1_000 * MS);
    // Another check begins; the owner kicks before it ends.
    pace.begin();
    switch.kick();
    assert!(!switch.is_slow());
    assert_eq!(
        pace.on_same(1_300 * MS, 1_200 * MS),
        None,
        "stale: no slow interval, no timer"
    );
    assert_eq!(events(&log), ["slow", "fast"]);
    // The next check began after the kick: slow again (the timer of the first spell is still armed).
    pace.begin();
    assert_eq!(pace.on_same(1_400 * MS, 1_300 * MS), None);
    assert!(switch.is_slow());
    assert_eq!(events(&log), ["slow", "fast", "slow"]);
}

/// With no switch (no timer, no GPU path, an owner that asked for a slow interval itself) it is the plain recheck: the
/// timer is armed only for a kept frame, and a deadline with none finds nothing.
#[test]
fn without_a_switch_it_is_the_plain_recheck() {
    let mut pace: Pace<&str> = Pace::new(None);
    pace.begin();
    assert_eq!(pace.on_same(1_100 * MS, 1_000 * MS), None);
    pace.on_changed();
    assert_eq!(pace.on_skip("a", 1_100 * MS, 1_050 * MS), Some(50 * MS));
    assert_eq!(pace.on_deadline(1_100 * MS), Due::Check("a"));
    assert_eq!(pace.on_deadline(1_200 * MS), Due::Nothing);
}
