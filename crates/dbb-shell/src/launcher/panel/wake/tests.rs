use super::*;

#[test]
fn start_arms_the_timer_and_stop_kills_it() {
    let mut w = Wake::default();
    w.session(Timer::Start(100), 1_000);
    assert_eq!(w.request(1_000), TimerRequest::Arm(100));
    assert_eq!(w.request(1_000), TimerRequest::Keep, "said once");
    w.session(Timer::Stop, 1_050);
    assert_eq!(w.request(1_050), TimerRequest::Cancel);
}

#[test]
fn keep_leaves_the_timer_alone() {
    let mut w = Wake::default();
    w.session(Timer::Keep, 0);
    assert_eq!(w.request(0), TimerRequest::Keep);
    w.session(Timer::Start(50), 0);
    w.request(0);
    w.session(Timer::Keep, 10);
    assert_eq!(w.request(10), TimerRequest::Keep);
}

#[test]
fn a_stop_with_nothing_running_asks_nothing() {
    let mut w = Wake::default();
    w.session(Timer::Stop, 0);
    assert_eq!(w.request(0), TimerRequest::Keep);
}

#[test]
fn start_counts_from_the_sessions_clock_not_from_the_moment_of_asking() {
    let mut w = Wake::default();
    // The call that took the clock was 40 ms ago.
    w.session(Timer::Start(100), 960);
    assert_eq!(w.request(1_000), TimerRequest::Arm(60));
}

#[test]
fn the_earliest_deadline_of_the_session_and_the_caret_wins() {
    let mut w = Wake::default();
    w.session(Timer::Start(3_000), 0);
    w.blink(Some(530));
    assert_eq!(w.request(0), TimerRequest::Arm(530));
    w.blink(None);
    assert_eq!(w.request(0), TimerRequest::Arm(3_000));
    w.session(Timer::Stop, 0);
    assert_eq!(w.request(0), TimerRequest::Cancel);
}

#[test]
fn a_fired_timer_is_killed_by_the_host_so_what_is_left_asks_again() {
    let mut w = Wake::default();
    w.session(Timer::Start(100), 0);
    w.blink(Some(500));
    w.request(0);
    let fired = w.fired(100);
    assert_eq!(
        fired,
        Fired {
            session: true,
            blink: false
        }
    );
    assert_eq!(
        w.request(100),
        TimerRequest::Arm(400),
        "the caret is still waiting: the host's timer must be armed again"
    );
}

#[test]
fn a_timer_with_nothing_due_cancels_nothing_and_keeps_waiting() {
    let mut w = Wake::default();
    w.session(Timer::Start(100), 0);
    w.request(0);
    let fired = w.fired(60);
    assert_eq!(
        fired,
        Fired {
            session: false,
            blink: false
        }
    );
    assert_eq!(w.request(60), TimerRequest::Arm(40));
}

#[test]
fn a_due_session_deadline_that_has_no_restart_stops_the_timer() {
    let mut w = Wake::default();
    w.session(Timer::Start(100), 0);
    w.request(0);
    assert!(w.fired(100).session);
    assert_eq!(w.request(100), TimerRequest::Cancel);
}
