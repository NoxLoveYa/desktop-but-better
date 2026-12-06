use super::*;

#[test]
fn a_refused_switch_asks_for_one_retry_only_when_the_caller_wants_it() {
    assert!(schedules(true, true, false));
    assert!(!schedules(true, false, false), "a caller that did not ask");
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

fn pending(input: Option<u32>, click: Option<u32>) -> Pending {
    Pending {
        target: 1,
        foreground_to: 1,
        input,
        click,
    }
}

#[test]
fn the_switcher_retry_needs_the_input_to_be_exactly_what_it_was() {
    let p = pending(Some(5_000), None);
    assert!(input_allows(&p, Some(5_000)));
    assert!(!input_allows(&p, Some(5_001)));
}

#[test]
fn a_dock_click_retry_allows_the_mouse_to_settle_but_not_other_input() {
    let p = pending(Some(5_010), Some(5_000));
    // The mouse moved a little after the release: still the click.
    assert!(input_allows(&p, Some(5_100)));
    // Input well after the click: the user went elsewhere.
    assert!(!input_allows(
        &p,
        Some(5_000 + crate::apps::pending::INPUT_GRACE_MS + 1)
    ));
    // The system does not say: not entitled.
    assert!(!input_allows(&p, None));
}

#[test]
fn a_newer_refusal_replaces_the_waiting_one() {
    let first = Pending {
        target: 1,
        foreground_to: 1,
        input: Some(10),
        click: None,
    };
    let second = Pending {
        target: 2,
        foreground_to: 3,
        input: Some(20),
        click: None,
    };
    // No app window in a test: the timer is not armed, the state still is.
    schedule(first);
    schedule(second);
    assert_eq!(PENDING.with(Cell::take), Some(second));
    assert_eq!(PENDING.with(Cell::take), None);
}
