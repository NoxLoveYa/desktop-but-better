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
fn an_elevated_foreground_window_sends_the_activation_to_the_helper_too() {
    assert_eq!(
        elevated_party(Some(7), Some(9)),
        Some(Elevated::Target(7)),
        "the target first"
    );
    assert_eq!(elevated_party(Some(7), None), Some(Elevated::Target(7)));
    assert_eq!(elevated_party(None, Some(9)), Some(Elevated::Front(9)));
    assert_eq!(
        elevated_party(None, None),
        None,
        "nothing elevated: the shell's own ladder"
    );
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
fn a_missing_pipe_runs_the_task_once_more_after_a_second() {
    assert!(!should_rerun_task(0, false));
    assert!(!should_rerun_task(RERUN_AFTER_MS - 1, false));
    assert!(should_rerun_task(RERUN_AFTER_MS, false));
    assert!(should_rerun_task(6000, false));
    assert!(!should_rerun_task(6000, true), "only once");
}
