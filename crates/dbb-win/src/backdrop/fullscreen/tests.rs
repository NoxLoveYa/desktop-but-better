use super::*;
use windows::Win32::UI::WindowsAndMessaging::{WS_MAXIMIZE, WS_OVERLAPPEDWINDOW, WS_POPUP};

fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
    Rect {
        left: l,
        top: t,
        right: rr,
        bottom: b,
    }
}

const MON: Rect = Rect {
    left: 0,
    top: 0,
    right: 2560,
    bottom: 1440,
};

#[test]
fn shell_classes_are_told_from_apps_and_the_task_switcher_from_the_rest_of_the_shell() {
    for c in [
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Windows.UI.Core.CoreWindow",
        "ControlCenterWindow",
        "Shell_InputSwitchTopLevelWindow",
        "ForegroundStaging",
        "XamlExplorerHostIslandWindow",
        "MultitaskingViewFrame",
        "TaskSwitcherWnd",
    ] {
        assert!(is_shell_class(c), "{c}");
    }
    assert!(!is_shell_class("Chrome_WidgetWin_1") && !is_shell_class("ApplicationFrameWindow"));
    for c in [
        "XamlExplorerHostIslandWindow",
        "MultitaskingViewFrame",
        "TaskSwitcherWnd",
    ] {
        assert!(is_task_switcher_class(c), "{c}");
    }
    assert!(!is_task_switcher_class("Progman") && !is_task_switcher_class("ControlCenterWindow"));
}

#[test]
fn a_borderless_window_over_the_monitor_is_fullscreen() {
    assert!(is_fullscreen_window(
        r(0, 0, 2560, 1440),
        MON,
        WS_POPUP.0,
        0
    ));
    // A frame a little bigger than the monitor still covers it.
    assert!(is_fullscreen_window(
        r(-1, -1, 2561, 1441),
        MON,
        WS_POPUP.0,
        0
    ));
}

#[test]
fn a_maximised_framed_window_is_not() {
    // The maximised window with its invisible borders covers the monitor but has a caption.
    assert!(!is_fullscreen_window(
        r(-8, -8, 2568, 1448),
        MON,
        WS_OVERLAPPEDWINDOW.0 | WS_MAXIMIZE.0,
        0
    ));
}

#[test]
fn a_window_that_stops_short_or_is_on_another_monitor_is_not() {
    assert!(!is_fullscreen_window(
        r(0, 0, 2560, 1400),
        MON,
        WS_POPUP.0,
        0
    ));
    assert!(!is_fullscreen_window(
        r(-2560, 0, 0, 1440),
        MON,
        WS_POPUP.0,
        0
    ));
    assert!(!is_fullscreen_window(
        r(100, 100, 2400, 1300),
        MON,
        WS_POPUP.0,
        0
    ));
}

#[test]
fn a_click_through_overlay_is_not() {
    assert!(!is_fullscreen_window(
        r(0, 0, 2560, 1440),
        MON,
        WS_POPUP.0,
        WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0
    ));
    // Layered alone (a game with a layered window) still counts.
    assert!(is_fullscreen_window(
        r(0, 0, 2560, 1440),
        MON,
        WS_POPUP.0,
        WS_EX_LAYERED.0
    ));
}

#[test]
fn only_the_foreground_or_the_fullscreen_window_reports_a_move() {
    assert!(relevant(Kind::Foreground, 1, None));
    // Another window's show or hide cannot change which window is in front.
    assert!(!relevant(Kind::Hide, 1, Some(2)));
    assert!(relevant(Kind::Hide, 2, Some(2)));
    assert!(!relevant(Kind::Reorder, 1, None));
    assert!(relevant(Kind::Location, 7, Some(7)));
    // 0x1 is no foreground window in this process and not the candidate.
    assert!(!relevant(Kind::Location, 1, Some(2)));
}
