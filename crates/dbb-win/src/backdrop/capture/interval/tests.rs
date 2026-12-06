use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use super::*;

pub(crate) const FAST: i64 = 10_000;
pub(crate) const SLOW: i64 = 1_000_000;

/// A switch whose setter records every interval it is asked to set (and refuses while `refuse` is set).
pub(crate) fn recording() -> (IntervalSwitch, Arc<Mutex<Vec<i64>>>, Arc<AtomicBool>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let refuse = Arc::new(AtomicBool::new(false));
    let switch = IntervalSwitch::new(FAST, SLOW);
    let (sink, no) = (log.clone(), refuse.clone());
    switch.attach(Box::new(move |interval| {
        if no.load(Ordering::SeqCst) {
            return false;
        }
        sink.lock().unwrap().push(interval);
        true
    }));
    (switch, log, refuse)
}

#[test]
fn the_interval_is_set_only_when_it_changes() {
    let (switch, log, _) = recording();
    switch.fast();
    switch.fast();
    assert!(log.lock().unwrap().is_empty(), "a session starts fast");
    assert!(switch.slow(0));
    assert!(switch.slow(0));
    assert!(switch.is_slow());
    switch.fast();
    switch.fast();
    switch.kick();
    assert_eq!(*log.lock().unwrap(), [SLOW, FAST]);
    assert_eq!(switch.sets(), 2);
}

#[test]
fn a_kick_is_fast_at_once_and_a_check_that_began_before_it_cannot_bring_slow_back() {
    let (switch, log, _) = recording();
    let since = switch.kicks();
    assert!(switch.slow(since));
    // The owner needs the next frame now, while a check that began earlier is still running.
    let early = switch.kicks();
    switch.kick();
    assert!(!switch.is_slow());
    assert!(!switch.slow(early), "stale: stays fast");
    assert_eq!(*log.lock().unwrap(), [SLOW, FAST]);
    assert!(
        switch.slow(switch.kicks()),
        "a check that began after is fine"
    );
}

#[test]
fn a_refused_set_is_tried_again_and_nothing_is_set_without_a_session() {
    let (switch, log, refuse) = recording();
    refuse.store(true, Ordering::SeqCst);
    assert!(!switch.slow(0), "refused: not slow");
    assert!(!switch.is_slow());
    refuse.store(false, Ordering::SeqCst);
    assert!(switch.slow(0));
    refuse.store(true, Ordering::SeqCst);
    switch.fast();
    assert!(switch.is_slow(), "the fast value was refused: still slow");
    refuse.store(false, Ordering::SeqCst);
    switch.fast();
    assert!(!switch.is_slow());
    assert_eq!(*log.lock().unwrap(), [SLOW, FAST]);
    switch.detach();
    assert!(!switch.slow(0), "the session is gone");
    switch.kick();
    assert_eq!(log.lock().unwrap().len(), 2);
}

#[test]
fn a_deferred_kick_sets_nothing_until_a_pool_thread_applies_it() {
    let (switch, log, _) = recording();
    assert!(switch.slow(0));
    let before = switch.kicks();
    switch.kick_deferred();
    assert_eq!(switch.kicks(), before + 1, "counted at once");
    assert!(switch.is_slow(), "the setter was not called by the kick");
    assert_eq!(*log.lock().unwrap(), [SLOW]);
    // The recheck timer (or the next frame) applies it, once.
    switch.take_wanted();
    switch.take_wanted();
    assert!(!switch.is_slow());
    assert_eq!(*log.lock().unwrap(), [SLOW, FAST]);
}

#[test]
fn a_check_made_stale_by_a_deferred_kick_applies_it_and_stays_fast() {
    let (switch, log, _) = recording();
    assert!(switch.slow(0));
    let early = switch.kicks();
    switch.kick_deferred();
    assert!(!switch.slow(early), "stale: not slow again");
    assert!(!switch.is_slow(), "and the fast value is set by this call");
    assert_eq!(*log.lock().unwrap(), [SLOW, FAST]);
    assert!(switch.slow(switch.kicks()), "a later check is fine");
}

#[test]
fn a_change_check_or_an_immediate_kick_settles_a_deferred_one() {
    let (switch, log, _) = recording();
    assert!(switch.slow(0));
    switch.kick_deferred();
    switch.fast();
    switch.take_wanted();
    assert_eq!(*log.lock().unwrap(), [SLOW, FAST], "fast once, not twice");
    assert!(switch.slow(switch.kicks()));
    switch.kick_deferred();
    switch.kick();
    switch.take_wanted();
    assert_eq!(*log.lock().unwrap(), [SLOW, FAST, SLOW, FAST]);
}

#[test]
fn a_refused_deferred_set_is_tried_again_by_the_next_caller() {
    let (switch, log, refuse) = recording();
    assert!(switch.slow(0));
    switch.kick_deferred();
    refuse.store(true, Ordering::SeqCst);
    switch.take_wanted();
    assert!(switch.is_slow(), "refused: still slow");
    refuse.store(false, Ordering::SeqCst);
    switch.take_wanted();
    assert!(!switch.is_slow());
    assert_eq!(*log.lock().unwrap(), [SLOW, FAST]);
}
