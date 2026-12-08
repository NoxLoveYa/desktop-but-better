use super::*;

fn minutes(base: Instant, m: u64) -> Instant {
    base + Duration::from_secs(m * 60)
}

#[test]
fn the_first_open_asks_and_nothing_is_pending_until_the_answer() {
    let t0 = Instant::now();
    let mut cache = Cache::default();
    assert!(!cache.pending());
    let epoch = cache.ask(t0).expect("the first open asks");
    assert!(!cache.pending());
    assert!(cache.answered(epoch, Ok(true), t0));
    assert!(cache.pending());
}

#[test]
fn no_second_question_while_the_first_has_not_returned() {
    let t0 = Instant::now();
    let mut cache = Cache::default();
    assert!(cache.ask(t0).is_some());
    assert_eq!(
        cache.ask(minutes(t0, 30)),
        None,
        "no timeout: one call in flight at most"
    );
    assert_eq!(cache.ask(minutes(t0, 600)), None);
}

#[test]
fn a_worker_that_did_not_start_leaves_no_call_in_flight() {
    let t0 = Instant::now();
    let mut cache = Cache::default();
    assert!(cache.ask(t0).is_some());
    cache.not_started();
    assert!(cache.ask(t0).is_some(), "the next open asks again");
}

#[test]
fn an_answer_is_trusted_for_ten_minutes_then_asked_again() {
    let t0 = Instant::now();
    let mut cache = Cache::default();
    let epoch = cache.ask(t0).unwrap();
    cache.answered(epoch, Ok(false), t0);
    assert_eq!(cache.ask(minutes(t0, 5)), None);
    assert_eq!(cache.ask(t0 + MAX_AGE - Duration::from_secs(1)), None);
    assert!(cache.ask(t0 + MAX_AGE).is_some());
}

#[test]
fn a_resume_drops_the_cache_so_the_next_open_asks_again() {
    let t0 = Instant::now();
    let mut cache = Cache::default();
    let epoch = cache.ask(t0).unwrap();
    cache.answered(epoch, Ok(true), t0);
    assert!(cache.pending());
    cache.resume();
    assert!(!cache.pending());
    assert!(cache.ask(minutes(t0, 1)).is_some());
}

#[test]
fn an_answer_to_a_question_asked_before_a_resume_is_not_kept() {
    let t0 = Instant::now();
    let mut cache = Cache::default();
    let old = cache.ask(t0).unwrap();
    cache.resume();
    // The call is still in flight: no second one, and its late answer does not fill the cache.
    assert_eq!(cache.ask(minutes(t0, 1)), None);
    assert!(!cache.answered(old, Ok(true), minutes(t0, 2)));
    assert!(!cache.pending());
    let new = cache
        .ask(minutes(t0, 3))
        .expect("asked again once the call returned");
    assert!(cache.answered(new, Ok(true), minutes(t0, 3)));
    assert!(cache.pending());
}

#[test]
fn an_answer_after_the_panel_closed_is_kept_for_the_next_open() {
    let t0 = Instant::now();
    let mut cache = Cache::default();
    let epoch = cache.ask(t0).unwrap();
    // The panel closed meanwhile; nothing is asked or dropped on a close, so the answer simply lands.
    cache.answered(epoch, Ok(true), minutes(t0, 1));
    assert!(cache.pending());
    assert_eq!(cache.ask(minutes(t0, 2)), None);
}

#[test]
fn a_failure_counts_as_not_pending_and_is_not_asked_again_at_once() {
    let t0 = Instant::now();
    let mut cache = Cache::default();
    let epoch = cache.ask(t0).unwrap();
    assert!(!cache.answered(epoch, Err("access denied".into()), t0));
    assert!(!cache.pending());
    assert!(cache.failure_logged);
    assert_eq!(cache.ask(minutes(t0, 1)), None);
    let epoch = cache.ask(minutes(t0, 11)).unwrap();
    cache.answered(epoch, Err("access denied".into()), minutes(t0, 11));
    assert!(!cache.pending());
}

#[test]
fn the_answer_reports_when_the_pending_flag_changed() {
    let t0 = Instant::now();
    let mut cache = Cache::default();
    let e = cache.ask(t0).unwrap();
    assert!(!cache.answered(e, Ok(false), t0));
    let e = cache.ask(minutes(t0, 11)).unwrap();
    assert!(cache.answered(e, Ok(true), minutes(t0, 11)));
    let e = cache.ask(minutes(t0, 22)).unwrap();
    assert!(!cache.answered(e, Ok(true), minutes(t0, 22)));
    let e = cache.ask(minutes(t0, 33)).unwrap();
    assert!(cache.answered(e, Ok(false), minutes(t0, 33)));
}
