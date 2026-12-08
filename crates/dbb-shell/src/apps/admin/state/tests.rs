use super::*;

#[test]
fn every_state_round_trips_through_the_atomic_byte() {
    for s in [
        HelperState::Off,
        HelperState::Starting,
        HelperState::Ready,
        HelperState::OutOfDate,
        HelperState::Rejected,
        HelperState::Failed,
    ] {
        assert_eq!(HelperState::from_u8(s as u8), s);
        assert!(!s.label().is_empty());
    }
    assert_eq!(
        HelperState::from_u8(200),
        HelperState::Off,
        "unknown reads as off"
    );
}

#[test]
fn a_version_mismatch_is_out_of_date_a_refusal_is_rejected_and_the_rest_is_failed() {
    assert_eq!(
        after_connect_error(&ConnectError::Version(9)),
        HelperState::OutOfDate
    );
    assert_eq!(
        after_connect_error(&ConnectError::Rejected("x".into())),
        HelperState::Rejected
    );
    for e in [
        ConnectError::NoPipe,
        ConnectError::Open("busy".into()),
        ConnectError::WrongServer("pid 4".into()),
        ConnectError::NotElevated("pid 4".into()),
        ConnectError::Handshake("timeout".into()),
    ] {
        assert_eq!(after_connect_error(&e), HelperState::Failed, "{e}");
    }
}

/// One test for everything that writes the global state: tests run in parallel and would overwrite each other's steps.
#[test]
fn the_helper_pid_is_known_only_while_ready_and_a_wait_for_starting_ends_at_the_change() {
    set_ready(4242);
    assert_eq!((state(), helper_pid()), (HelperState::Ready, 4242));
    set(HelperState::Failed);
    assert_eq!((state(), helper_pid()), (HelperState::Failed, 0));

    // Not starting: the wait returns at once, whatever the limit.
    assert_eq!(
        wait_while_starting(Duration::from_secs(60)),
        HelperState::Failed
    );

    // Starting: the wait ends when the state changes, long before its limit.
    set(HelperState::Starting);
    let waiter = std::thread::spawn(|| wait_while_starting(Duration::from_secs(60)));
    std::thread::sleep(Duration::from_millis(50));
    assert!(!waiter.is_finished(), "still starting");
    set_ready(7);
    assert_eq!(waiter.join().unwrap(), HelperState::Ready);

    // Starting for good: the limit ends the wait.
    set(HelperState::Starting);
    assert_eq!(
        wait_while_starting(Duration::from_millis(50)),
        HelperState::Starting
    );
    set(HelperState::Off);
}
