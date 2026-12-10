//! What the window procedure routes of the dock extras, and what it leaves to `DefWindowProcW`.
//!
//! No app state exists in these tests: a routed message queues a job that has nothing to run on and is dropped, so only
//! "was the message claimed" is observable (that is the point).

use super::*;
use windows::Win32::UI::WindowsAndMessaging::WM_SYSCOMMAND;

/// `SC_SCREENSAVE`: the screensaver corner posts it to the app window (`docs/dock-extras.md` 6.5).
const SC_SCREENSAVE: usize = 0xF140;

fn claimed(msg: u32, wp: usize) -> bool {
    extras_message(msg, WPARAM(wp), LPARAM(0), Tag(msg, 0)).is_some()
}

#[test]
fn every_dock_extras_message_and_timer_is_routed() {
    for msg in [
        WM_APP_JUMP,
        WM_APP_STACK,
        WM_APP_DRAG_OUT,
        WM_APP_DROP,
        WM_APP_BIN_NOTIFY,
        WM_APP_BIN_KEY,
        WM_APP_BIN,
        WM_APP_CORNER,
    ] {
        assert!(claimed(msg, 0), "message {msg:#x}");
    }
    for timer in [TIMER_JUMP_BUDGET, TIMER_STACK_SETTLE, TIMER_BIN_SETTLE] {
        assert!(claimed(WM_TIMER, timer), "timer {timer}");
    }
    // Another timer of the app window is not theirs.
    assert!(!claimed(WM_TIMER, TIMER_RELAYOUT));
}

#[test]
fn the_screensaver_command_reaches_the_default_window_procedure() {
    let (hwnd, wp, lp) = (HWND::default(), WPARAM(SC_SCREENSAVE), LPARAM(0));
    let tag = Tag(WM_SYSCOMMAND, 0);
    assert!(os_message(hwnd, WM_SYSCOMMAND, wp, lp).is_none());
    assert!(app_message(WM_SYSCOMMAND, wp, lp, tag).is_none());
    assert!(power_message(hwnd, WM_SYSCOMMAND, wp, lp, tag).is_none());
    assert!(timer_message(hwnd, WM_SYSCOMMAND, wp, lp, tag).is_none());
    assert!(extras_message(WM_SYSCOMMAND, wp, lp, tag).is_none());
    assert!(routed_message(WM_SYSCOMMAND, wp, lp, tag).is_none());
    assert!(session_message(WM_SYSCOMMAND, wp, tag).is_none());
    // And the shell menu's forwarder leaves it alone too.
    assert!(dbb_win::shell_item::menu_message(WM_SYSCOMMAND, SC_SCREENSAVE, 0).is_none());
}
