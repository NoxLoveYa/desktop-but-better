use super::*;

#[test]
fn forwarded_set() {
    for m in [
        WM_COPYDATA,
        WM_COMMAND,
        WM_SYSCOMMAND,
        WM_USER,
        0x05B4,
        0x7FFF,
        0x8000,
        WM_APP_LAST,
    ] {
        assert!(should_forward(m), "{m:#x}");
    }
}

#[test]
fn housekeeping_and_registered_messages_stay_here() {
    // WM_NCCREATE, WM_CREATE, WM_DESTROY, WM_PAINT, WM_TIMER, WM_CLOSE, WM_SETTINGCHANGE, WM_DISPLAYCHANGE,
    // WM_WINDOWPOSCHANGING, WM_QUERYENDSESSION, WM_ENDSESSION, then the registered range (TaskbarCreated).
    for m in [
        0x81,
        0x01,
        0x02,
        0x0F,
        0x113,
        0x10,
        0x1A,
        0x7E,
        0x46,
        0x11,
        0x16,
        REGISTERED_FIRST,
        0xC123,
        0xFFFF,
    ] {
        assert!(!should_forward(m), "{m:#x}");
    }
}

#[test]
fn interesting_messages() {
    assert!(is_interesting(WM_COPYDATA) && is_interesting(0xC001) && is_interesting(0x401));
    assert!(!is_interesting(0x0F) && !is_interesting(0x81));
}
