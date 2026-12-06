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
