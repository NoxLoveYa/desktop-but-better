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

#[test]
fn the_helper_pid_is_known_only_while_ready() {
    set_ready(4242);
    assert_eq!((state(), helper_pid()), (HelperState::Ready, 4242));
    set(HelperState::Failed);
    assert_eq!((state(), helper_pid()), (HelperState::Failed, 0));
    set(HelperState::Off);
}
