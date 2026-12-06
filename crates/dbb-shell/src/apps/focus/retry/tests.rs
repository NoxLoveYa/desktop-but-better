use super::*;

#[test]
fn a_refused_switch_asks_for_one_retry_only_when_the_caller_wants_it() {
    assert!(schedules(true, true, false));
    assert!(!schedules(true, false, false), "the dock never retries");
    assert!(
        !schedules(false, true, false),
        "nothing to retry after a success"
    );
}

#[test]
fn the_retry_never_schedules_another() {
    // The retry is itself a refused raise: at most once.
    assert!(!schedules(true, true, true));
}

#[test]
fn the_retry_runs_only_while_no_other_input_happened() {
    assert!(input_unchanged(Some(5_000), Some(5_000)));
    assert!(
        !input_unchanged(Some(5_000), Some(5_001)),
        "a key or a move since"
    );
    assert!(
        !input_unchanged(Some(u32::MAX), Some(3)),
        "the tick wrapped: that is input too"
    );
}

#[test]
fn an_unreadable_input_time_means_no_retry() {
    assert!(!input_unchanged(None, Some(5_000)));
    assert!(!input_unchanged(Some(5_000), None));
    assert!(!input_unchanged(None, None));
}

#[test]
fn a_newer_refusal_replaces_the_waiting_one() {
    let first = Pending {
        target: 1,
        foreground_to: 1,
        input: Some(10),
    };
    let second = Pending {
        target: 2,
        foreground_to: 3,
        input: Some(20),
    };
    // No app window in a test: the timer is not armed, the state still is.
    schedule(first);
    schedule(second);
    assert_eq!(PENDING.with(Cell::take), Some(second));
    assert_eq!(PENDING.with(Cell::take), None);
}
