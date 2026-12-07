use super::*;

const ALL: [HelperState; 6] = [
    HelperState::Off,
    HelperState::Starting,
    HelperState::Ready,
    HelperState::OutOfDate,
    HelperState::Rejected,
    HelperState::Failed,
];

#[test]
fn a_normal_window_never_goes_to_the_helper() {
    for s in ALL {
        assert_eq!(route(false, s), Route::Normal, "{s:?}");
    }
}

#[test]
fn an_elevated_window_goes_to_the_helper_only_while_it_is_ready() {
    for s in ALL {
        let want = if s == HelperState::Ready {
            Route::Helper
        } else {
            Route::Normal
        };
        assert_eq!(route(true, s), want, "{s:?}");
    }
}

#[test]
fn the_helper_may_join_threads_only_while_entitled_and_never_a_fullscreen_apps() {
    let f = |attach, front, target| {
        let j = join_flags(attach, 0x1234, front, target);
        (j.join_front, j.join_target)
    };
    assert_eq!(f(true, false, false), (true, true));
    assert_eq!(
        f(true, true, false),
        (false, true),
        "a fullscreen app in front"
    );
    assert_eq!(f(true, false, true), (true, false), "a fullscreen target");
    assert_eq!(f(true, true, true), (false, false));
    for (front, target) in [(false, false), (true, false), (false, true), (true, true)] {
        assert_eq!(
            f(false, front, target),
            (false, false),
            "not entitled: {front} {target}"
        );
    }
}

#[test]
fn a_failed_helper_restarts_on_a_click_only_after_the_cooldown_and_on_an_event_at_once() {
    assert!(may_start(false, None), "never failed");
    assert!(!may_start(false, Some(0)));
    assert!(!may_start(false, Some(COOLDOWN_MS - 1)));
    assert!(may_start(false, Some(COOLDOWN_MS)));
    assert!(
        may_start(true, Some(0)),
        "the setting, a display or a session change"
    );
}

#[test]
fn without_a_front_window_there_is_no_front_thread_to_join() {
    let j = join_flags(true, 0, false, false);
    assert_eq!((j.join_front, j.join_target), (false, true));
}

#[test]
fn the_request_names_the_front_window_only_when_a_join_is_allowed() {
    let none = join_flags(false, 0x1234, false, false);
    assert_eq!(front_for_request(none, 0x1234), 0);
    let both = join_flags(true, 0x1234, false, false);
    assert_eq!(front_for_request(both, 0x1234), 0x1234);
    // No front window, a target join: the helper compares against none.
    let target_only = join_flags(true, 0, false, false);
    assert_eq!(front_for_request(target_only, 0), 0);
    // Only the target joins (a fullscreen app in front): the front window is still the one the answer was read on.
    let target_only = join_flags(true, 0x1234, true, false);
    assert_eq!(front_for_request(target_only, 0x1234), 0x1234);
    // A sign-extended handle keeps its number.
    assert_eq!(front_for_request(both, -0x1000), -0x1000);
}

#[test]
fn a_front_window_named_without_a_front_join_is_what_the_helper_reads_as_fullscreen() {
    // `ops::decide` guesses `front_fullscreen` from exactly this shape: a front window in the request, `join_front` off.
    let j = join_flags(true, 0x1234, true, false);
    assert!(!j.join_front && front_for_request(j, 0x1234) != 0);
    // Not entitled: no front is named at all, so no fullscreen is guessed.
    let j = join_flags(false, 0x1234, true, false);
    assert_eq!(front_for_request(j, 0x1234), 0);
    // A front that is no fullscreen app is joined.
    assert!(join_flags(true, 0x1234, false, false).join_front);
}

#[test]
fn a_restore_follows_only_an_activation_that_took_the_foreground() {
    assert!(restore_follows(Status::Ok));
    assert!(!restore_follows(Status::Refused));
    assert!(!restore_follows(Status::NotUsable));
}

#[test]
fn a_missing_pipe_runs_the_task_once_more_after_a_second() {
    assert!(!should_rerun_task(0, false));
    assert!(!should_rerun_task(RERUN_AFTER_MS - 1, false));
    assert!(should_rerun_task(RERUN_AFTER_MS, false));
    assert!(should_rerun_task(6000, false));
    assert!(!should_rerun_task(6000, true), "only once");
}
