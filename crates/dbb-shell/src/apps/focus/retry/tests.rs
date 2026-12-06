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
fn the_retry_gets_no_key_even_with_the_setting_on() {
    assert!(RETRY_KEY.is_none());
    // The first raise of a dock click had its pair; the retry has none, whatever the setting says.
    assert_eq!(super::super::dock_key(true).map(|k| k.left), Some(1));
    assert!(RETRY_KEY.map_or(0, |k| k.left) == 0);
}

fn pending(since: u32) -> Pending {
    Pending {
        target: 1,
        foreground_to: 1,
        since,
    }
}

const GRACE: u32 = crate::apps::pending::INPUT_GRACE_MS;

#[test]
fn the_switcher_retry_survives_the_users_own_key_releases() {
    // The anchor is Alt's release (the commit tick). Tab, Shift and the like come up a few ms later: the last input then
    // is not the commit's own tick, and the retry still runs.
    let p = Pending {
        since: Entitlement::Switch {
            commit: Some(5_000),
        }
        .anchor(5_020),
        ..pending(0)
    };
    assert_eq!(p.since, 5_000);
    assert!(input_allows(&p, Some(5_000)));
    assert!(input_allows(&p, Some(5_012)), "a key coming up after Alt");
    assert!(input_allows(&p, Some(5_000 + GRACE)));
}

#[test]
fn the_switcher_retry_stops_for_input_well_after_the_commit() {
    let p = pending(5_000);
    assert!(!input_allows(&p, Some(5_000 + GRACE + 1)));
    // The tick wrapped far ahead of the gesture: that is other input too.
    assert!(!input_allows(&pending(u32::MAX - 10), Some(3 + GRACE)));
}

#[test]
fn an_unreadable_input_time_means_no_retry() {
    assert!(!input_allows(&pending(5_000), None));
}

#[test]
fn a_dock_click_retry_allows_the_mouse_to_settle_but_not_other_input() {
    let p = Pending {
        since: Entitlement::Click { at: 5_000 }.anchor(5_030),
        ..pending(0)
    };
    // The mouse moved a little after the release: still the click.
    assert!(input_allows(&p, Some(5_100)));
    // Input well after the click: the user went elsewhere.
    assert!(!input_allows(&p, Some(5_000 + GRACE + 1)));
    // The system does not say: not entitled.
    assert!(!input_allows(&p, None));
}

#[test]
fn the_anchor_is_the_click_then_the_commit_then_the_refusal() {
    assert_eq!(Entitlement::Click { at: 10 }.anchor(99), 10);
    assert_eq!(Entitlement::Switch { commit: Some(20) }.anchor(99), 20);
    assert_eq!(Entitlement::Switch { commit: None }.anchor(99), 99);
    assert_eq!(Entitlement::Foreground.anchor(99), 99);
}

#[test]
fn a_newer_refusal_replaces_the_waiting_one() {
    let first = pending(10);
    let second = Pending {
        target: 2,
        foreground_to: 3,
        since: 20,
    };
    // No app window in a test: the timer is not armed, the state still is.
    schedule(first);
    schedule(second);
    assert_eq!(PENDING.with(Cell::take), Some(second));
    assert_eq!(PENDING.with(Cell::take), None);
}

#[test]
fn the_timer_takes_the_waiting_retry_and_runs_it_once() {
    // A window that is gone: the retry ends at its first check, touching nothing (and without a window of ours there is
    // no timer to kill: `kill_timer` is a no-op then).
    schedule(pending(10));
    assert_eq!(retry(pending(10)), "the window is gone");
    on_timer();
    assert_eq!(PENDING.with(Cell::take), None, "the retry was taken");
    // A second timer message finds nothing to do.
    on_timer();
    assert_eq!(PENDING.with(Cell::take), None);
}
