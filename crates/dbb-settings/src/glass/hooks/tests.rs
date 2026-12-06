use super::*;

/// `WM_WINDOWPOSCHANGED` flags: 0 is a z-order change too (`SWP_NOZORDER` is not set).
const NO_FLAGS: u32 = 0;

#[test]
fn the_messages_of_the_hook_decode_to_window_messages() {
    let never = || -> u32 { panic!("the flags are read for WM_WINDOWPOSCHANGED only") };
    assert_eq!(
        decode(WM_ENTERSIZEMOVE, 0, never),
        Some(WindowMsg::EnterSizeMove)
    );
    assert_eq!(
        decode(WM_EXITSIZEMOVE, 0, never),
        Some(WindowMsg::ExitSizeMove)
    );
    assert_eq!(
        decode(WM_SETTINGCHANGE, 0, never),
        Some(WindowMsg::SettingChange)
    );
    assert_eq!(decode(WM_POWERBROADCAST, 0, never), Some(WindowMsg::Power));
    assert_eq!(
        decode(WM_SHOWWINDOW, 1, never),
        Some(WindowMsg::Shown(true))
    );
    assert_eq!(
        decode(WM_SHOWWINDOW, 0, never),
        Some(WindowMsg::Shown(false))
    );
    // A message nobody asked for passes unseen.
    assert_eq!(decode(0x0200 /* WM_MOUSEMOVE */, 0, never), None);
}

#[test]
fn a_size_message_says_minimised_or_not() {
    let none = || NO_FLAGS;
    assert_eq!(decode(WM_SIZE, 1, none), Some(WindowMsg::Minimised(true)));
    assert_eq!(
        decode(WM_SIZE, 0, none),
        Some(WindowMsg::Minimised(false)),
        "restored"
    );
    assert_eq!(
        decode(WM_SIZE, 2, none),
        Some(WindowMsg::Minimised(false)),
        "maximised"
    );
    assert_eq!(
        decode(WM_SIZE, 3, none),
        None,
        "SIZE_MAXSHOW is about pop-ups"
    );
}

#[test]
fn only_a_window_pos_change_with_a_z_order_change_is_forwarded() {
    assert_eq!(
        decode(WM_WINDOWPOSCHANGED, 0, || NO_FLAGS),
        Some(WindowMsg::ZOrder)
    );
    assert_eq!(decode(WM_WINDOWPOSCHANGED, 0, || SWP_NOZORDER.0), None);
    // A move that also kept the order, with other flags set.
    assert_eq!(
        decode(WM_WINDOWPOSCHANGED, 0, || SWP_NOZORDER.0 | 0x0010),
        None
    );
}
