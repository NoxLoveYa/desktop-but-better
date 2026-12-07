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
        let j = join_flags(attach, front, target);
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
