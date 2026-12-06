use super::*;

const CORE: &str = "Windows.UI.Core.CoreWindow";

/// A visible, uncloaked window of another process, with no taskbar owner.
fn win<'a>(class: &'a str, exe: &'a str) -> Window<'a> {
    Window {
        exists: true,
        visible: true,
        cloaked: false,
        class,
        exe,
        in_shell_process: false,
        owner_is_taskbar: false,
    }
}

fn shell<'a>(class: &'a str) -> Window<'a> {
    Window {
        in_shell_process: true,
        ..win(class, "explorer.exe")
    }
}

#[test]
fn the_shell_hosts_count_other_core_windows_do_not() {
    for exe in [
        "StartMenuExperienceHost.exe",
        "SearchHost.exe",
        "SearchApp.exe",
        "ShellExperienceHost.exe",
        "searchhost.EXE",
    ] {
        assert_eq!(classify(&win(CORE, exe)), Surface::Taskbar, "{exe}");
    }
    // A CoreWindow of an ordinary UWP app, or of unknown origin, is an app; so is a shell host's other class.
    assert_eq!(classify(&win(CORE, "Calculator.exe")), Surface::Other);
    assert_eq!(classify(&win(CORE, "")), Surface::Other);
    assert_eq!(classify(&win("Notepad", "SearchHost.exe")), Surface::Other);
    assert_eq!(classify(&win("", "")), Surface::Other);
    assert!(needs_exe(CORE) && !needs_exe("Shell_TrayWnd"));
}

#[test]
fn a_window_of_the_shell_process_is_the_taskbar_except_file_windows_and_the_desktop() {
    // The taskbars, the overflow and thumbnail windows, the XAML menus and jump lists: no class list needed.
    for c in [
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow",
        "TaskListThumbnailWnd",
        "XamlExplorerHostIslandWindow",
        "#32768",
        "SomeClassOfTheNextWindowsBuild",
    ] {
        assert_eq!(classify(&shell(c)), Surface::Taskbar, "{c}");
    }
    for c in ["CabinetWClass", "Progman", "WorkerW"] {
        assert_eq!(classify(&shell(c)), Surface::Other, "{c}");
    }
    // The same class in another process is no taskbar.
    assert_eq!(classify(&win("Shell_TrayWnd", "evil.exe")), Surface::Other);
}

#[test]
fn a_window_owned_by_a_taskbar_window_is_the_taskbar_whatever_its_process() {
    let w = Window {
        owner_is_taskbar: true,
        ..win("#32768", "other.exe")
    };
    assert_eq!(classify(&w), Surface::Taskbar);
    // Even a file window class: the owner decides.
    let w = Window {
        owner_is_taskbar: true,
        in_shell_process: true,
        ..win("CabinetWClass", "explorer.exe")
    };
    assert_eq!(classify(&w), Surface::Taskbar);
    assert!(
        is_taskbar_window_class("Shell_TrayWnd")
            && is_taskbar_window_class("Shell_SecondaryTrayWnd")
    );
    assert!(!is_taskbar_window_class("CabinetWClass") && !is_taskbar_window_class(""));
}

#[test]
fn a_window_that_is_gone_hidden_or_cloaked_is_ignored() {
    let base = shell("Shell_TrayWnd");
    assert_eq!(
        classify(&Window {
            exists: false,
            ..base
        }),
        Surface::Ignored
    );
    assert_eq!(
        classify(&Window {
            visible: false,
            ..base
        }),
        Surface::Ignored
    );
    assert_eq!(
        classify(&Window {
            cloaked: true,
            ..base
        }),
        Surface::Ignored
    );
    // An app's hidden window before its tray menu, with or without a taskbar owner.
    assert_eq!(
        classify(&Window {
            visible: false,
            ..win("TrayHost", "app.exe")
        }),
        Surface::Ignored
    );
    assert_eq!(
        classify(&Window {
            visible: false,
            owner_is_taskbar: true,
            ..win("X", "")
        }),
        Surface::Ignored
    );
    assert_eq!(classify(&Window::default()), Surface::Ignored);
}

#[test]
fn a_reveal_ends_when_the_foreground_leaves_the_taskbar() {
    let mut r = Reveal::default();
    assert!(!r.is_active());
    r.start(1_000, false, None);
    assert_eq!(r.deadline(), Some(1_000 + REVEAL_TIMEOUT_MS));
    assert_eq!(r.foreground(1_050, Surface::Taskbar), Foreground::Keep); // the taskbar got the focus
    assert_eq!(
        r.deadline(),
        None,
        "no timeout once the taskbar had the focus"
    );
    assert_eq!(r.foreground(1_060, Surface::Taskbar), Foreground::Keep); // a flyout of the taskbar: still the taskbar
    assert_eq!(r.foreground(1_070, Surface::Other), Foreground::Leave);
    assert!(!r.is_active());
    assert_eq!(
        r.foreground(1_080, Surface::Other),
        Foreground::Keep,
        "no reveal: nothing to leave"
    );
}

#[test]
fn an_ignored_foreground_never_ends_a_reveal() {
    // The tray icon's app gives a hidden window the foreground before it shows its menu.
    let mut r = Reveal::default();
    r.start(0, true, None);
    assert_eq!(r.foreground(5_000, Surface::Ignored), Foreground::Keep);
    assert!(r.is_active());
    assert_eq!(r.foreground(5_001, Surface::Taskbar), Foreground::Keep);
    assert_eq!(r.foreground(9_000, Surface::Ignored), Foreground::Keep);
    assert!(r.is_active());
    assert_eq!(r.foreground(9_001, Surface::Other), Foreground::Leave);
}

#[test]
fn an_ignored_foreground_arms_one_recheck_only_after_the_taskbar_had_the_focus() {
    let mut r = Reveal::default();
    r.start(0, false, None);
    r.foreground(10, Surface::Ignored);
    assert_eq!(
        r.deadline(),
        Some(REVEAL_TIMEOUT_MS),
        "before: the timeout covers it"
    );
    assert!(!r.recheck_due(u64::MAX));
    r.foreground(20, Surface::Taskbar);
    assert_eq!(r.deadline(), None);
    r.foreground(3_000, Surface::Ignored);
    assert_eq!(r.deadline(), Some(3_000 + RECHECK_MS));
    r.foreground(3_500, Surface::Ignored); // a second one does not move the bound
    assert_eq!(r.deadline(), Some(3_000 + RECHECK_MS));
    assert!(!r.recheck_due(3_999) && r.recheck_due(4_000));
    r.foreground(3_600, Surface::Taskbar); // back on the taskbar: nothing to re-check
    assert_eq!(r.deadline(), None);
    assert!(!r.recheck_due(u64::MAX));
}

#[test]
fn the_recheck_follows_the_foreground_and_is_bounded() {
    let mut r = Reveal::default();
    r.start(0, true, None);
    r.foreground(100, Surface::Ignored);
    assert_eq!(r.recheck(1_100, Surface::Taskbar), Foreground::Keep);
    assert_eq!(r.deadline(), None);
    // Another window: over.
    r.foreground(2_000, Surface::Ignored);
    assert_eq!(r.recheck(3_000, Surface::Other), Foreground::Leave);
    assert!(!r.is_active());
    // Still ignored: re-armed until REVEAL_TIMEOUT_MS after the first ignored foreground.
    r.start(0, true, None);
    r.foreground(100, Surface::Ignored);
    assert_eq!(r.recheck(1_100, Surface::Ignored), Foreground::Keep);
    assert_eq!(r.deadline(), Some(2_100));
    assert_eq!(
        r.recheck(100 + REVEAL_TIMEOUT_MS - 1, Surface::Ignored),
        Foreground::Keep
    );
    assert_eq!(
        r.recheck(100 + REVEAL_TIMEOUT_MS, Surface::Ignored),
        Foreground::Leave
    );
    assert!(!r.is_active());
    assert_eq!(
        r.recheck(u64::MAX, Surface::Other),
        Foreground::Keep,
        "no reveal"
    );
}

#[test]
fn a_resync_carries_the_owed_focus_request_only_in_the_first_second() {
    let mut r = Reveal::default();
    assert!(!r.started_within_resync_window(0));
    r.start(5_000, false, None);
    assert!(r.started_within_resync_window(5_000 + RESYNC_FOCUS_MS));
    assert!(!r.started_within_resync_window(5_000 + RESYNC_FOCUS_MS + 1));
    r.drop_focus_request();
    assert!(!r.take_focus_request());
}

#[test]
fn the_window_the_user_came_from_does_not_end_it_before_the_taskbar_had_the_focus() {
    let mut r = Reveal::default();
    r.start(0, false, None);
    assert_eq!(r.foreground(10, Surface::Other), Foreground::Keep); // the closing menu gives the focus back
    assert!(r.is_active());
    assert_eq!(r.foreground(20, Surface::Taskbar), Foreground::Keep);
    assert_eq!(r.foreground(30, Surface::Other), Foreground::Leave);
}

#[test]
fn a_foreground_that_is_on_the_taskbar_at_the_start_can_leave_at_once() {
    let mut r = Reveal::default();
    r.start(0, true, None);
    assert_eq!(r.deadline(), None);
    assert_eq!(r.foreground(1, Surface::Other), Foreground::Leave);
}

#[test]
fn a_late_other_foreground_drops_the_pending_focus_request() {
    let mut r = Reveal::default();
    r.start(1_000, false, None);
    // Early (the closing menu): the request stays.
    assert_eq!(
        r.foreground(1_000 + LATE_FOCUS_MS, Surface::Other),
        Foreground::Keep
    );
    assert!(r.take_focus_request());
    // Late: an app took the focus; a show event after that must not steal it back.
    r.start(1_000, false, None);
    assert_eq!(
        r.foreground(1_000 + LATE_FOCUS_MS + 1, Surface::Other),
        Foreground::Keep
    );
    assert!(r.is_active(), "the timeout still ends it");
    assert!(!r.take_focus_request());
    // A late hidden window is not "another window".
    r.start(1_000, false, None);
    r.foreground(5_000, Surface::Ignored);
    assert!(r.take_focus_request());
}

#[test]
fn the_timeout_ends_a_reveal_the_taskbar_never_got_the_focus_in() {
    let mut r = Reveal::default();
    r.start(5_000, false, None);
    assert!(!r.expire(5_000 + REVEAL_TIMEOUT_MS - 1));
    assert!(r.is_active());
    assert!(r.expire(5_000 + REVEAL_TIMEOUT_MS));
    assert!(!r.is_active());
    assert!(!r.expire(u64::MAX), "nothing left to expire");
    assert_eq!(r.deadline(), None);
}

#[test]
fn the_timeout_does_not_end_a_reveal_while_the_taskbar_has_the_focus() {
    let mut r = Reveal::default();
    r.start(0, false, None);
    r.foreground(1, Surface::Taskbar);
    assert!(!r.expire(u64::MAX));
    assert!(r.is_active());
}

#[test]
fn stop_ends_it_and_reports_whether_one_ran() {
    let mut r = Reveal::default();
    assert!(!r.stop());
    r.start(0, false, None);
    assert!(r.stop());
    assert!(!r.is_active());
    assert!(!r.stop());
}

#[test]
fn a_second_start_renews_the_timeout_the_focus_request_and_the_monitor() {
    let mut r = Reveal::default();
    r.start(0, false, Some((10, 20)));
    assert_eq!(r.point(), Some((10, 20)));
    assert!(r.take_focus_request());
    assert!(!r.take_focus_request(), "once per start");
    r.start(4_000, false, None);
    assert_eq!(r.deadline(), Some(4_000 + REVEAL_TIMEOUT_MS));
    assert_eq!(r.point(), None);
    assert!(r.take_focus_request());
}

#[test]
fn no_focus_request_once_the_taskbar_has_the_focus_or_without_a_reveal() {
    let mut r = Reveal::default();
    assert!(!r.take_focus_request());
    assert_eq!(r.point(), None);
    r.start(0, true, None);
    assert!(!r.take_focus_request());
    r.start(0, false, None);
    r.foreground(1, Surface::Taskbar);
    assert!(!r.take_focus_request());
}

#[test]
fn the_focus_goes_to_the_taskbar_on_the_monitor_of_the_request_else_the_primary() {
    // (hwnd, is_primary, monitor)
    let bars = [(0x10, true, 1), (0x20, false, 2), (0x30, false, 3)];
    assert_eq!(pick_target(&bars, Some(2)), Some(0x20));
    assert_eq!(pick_target(&bars, Some(1)), Some(0x10));
    assert_eq!(
        pick_target(&bars, Some(9)),
        Some(0x10),
        "no taskbar there: the primary"
    );
    assert_eq!(pick_target(&bars, None), Some(0x10));
    assert_eq!(
        pick_target(&bars[1..], None),
        None,
        "no primary, no request monitor"
    );
    assert_eq!(pick_target::<i32>(&[], Some(1)), None);
}
