use super::*;

#[test]
fn the_errors_of_a_lost_service_are_told_from_ordinary_failures() {
    // RPC_E_DISCONNECTED, RPC_S_SERVER_UNAVAILABLE, RPC_S_CALL_FAILED, RPC_E_SERVER_DIED.
    for code in [0x8001_0108_u32, 0x8007_06BA, 0x8007_06BE, 0x8001_0007] {
        assert!(service_gone(code as i32), "{code:#x}");
    }
    // E_FAIL, E_INVALIDARG, E_POINTER, E_ACCESSDENIED, success.
    for code in [0x8000_4005_u32, 0x8007_0057, 0x8000_4003, 0x8007_0005, 0] {
        assert!(!service_gone(code as i32), "{code:#x}");
    }
}

#[test]
fn the_retry_waits_longer_after_each_failure_up_to_a_minute() {
    let secs: Vec<u64> = (0..8).map(|n| retry_delay(n).as_secs()).collect();
    assert_eq!(secs, [5, 10, 20, 40, 60, 60, 60, 60]);
    assert_eq!(retry_delay(u32::MAX).as_secs(), 60, "no overflow");
}

#[test]
fn a_dead_session_is_a_resync_while_the_manager_still_lists_sessions() {
    // RPC_E_DISCONNECTED, RPC_E_INVALID_OBJECT, RPC_S_SERVER_UNAVAILABLE.
    for code in [0x8001_0108_u32, 0x8001_0114, 0x8007_06BA] {
        assert_eq!(judge(code as i32, || true), Failure::Resync, "{code:#x}");
    }
}

#[test]
fn the_service_is_lost_only_when_the_manager_fails_too() {
    assert_eq!(judge(0x8001_0108_u32 as i32, || false), Failure::Lost);
}

#[test]
fn an_ordinary_failure_is_ignored_without_asking_the_manager() {
    for code in [0x8000_4005_u32, 0x8007_0057, 0x8007_0005] {
        let outcome = judge(code as i32, || {
            panic!("the manager is not asked for {code:#x}")
        });
        assert_eq!(outcome, Failure::Ignore);
    }
}
