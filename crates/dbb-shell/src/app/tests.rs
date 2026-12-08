use super::*;
use crate::bar::Rect;
use crate::guard::EXIT_RESTART;

#[test]
fn the_taskbar_goes_only_when_a_bar_is_visible_or_there_is_none_to_wait_for() {
    // A slow GPU start: bars are wanted, none is shown (strips reserved, nothing drawn): the Windows taskbar stays.
    assert!(!ReadyGate::default().poll(false, false, 0));
    // The first bar showed: the guard may hide it (one monitor ready is enough).
    assert!(ReadyGate::default().poll(false, false, 1));
    assert!(ReadyGate::default().poll(false, false, 2));
    // `top_bar.enabled` and `dock.enabled` both off: nothing will ever show.
    assert!(ReadyGate::default().poll(false, true, 0));
    // The first layout is not over.
    assert!(!ReadyGate::default().poll(true, false, 1));
    assert!(!ReadyGate::default().poll(true, true, 0));
}

#[test]
fn bars_wanted_but_none_made_are_not_ready() {
    // Every `create_bar` failed (or the monitors are gone): 0 bars exist, but the settings want some. Not "both
    // disabled": the Windows taskbar stays, the guard's 90 s timeout restarts the UI or restores for good.
    let mut gate = ReadyGate::default();
    assert!(!gate.poll(false, false, 0));
    assert!(!gate.sent);
}

#[test]
fn a_bar_shown_by_a_later_layout_sends_ready_once() {
    let mut gate = ReadyGate::default();
    // The end of the first layout: explorer hung, no bar is placed or shown.
    assert!(!gate.poll(false, false, 0));
    // The 1 s retry (or TaskbarCreated, a monitor change, the end of the warm-up) shows one.
    assert!(gate.poll(false, false, 1));
    // Every later layout asks again: nothing more goes out.
    assert!(!gate.poll(false, false, 1));
    assert!(!gate.poll(false, false, 2));
}

fn monitor(device: &str, left: i32, right: i32) -> MonitorDesc {
    MonitorDesc {
        device: device.into(),
        handle: 1,
        rect: Rect {
            left,
            top: 0,
            right,
            bottom: 1080,
        },
        dpi: 96,
        refresh_hz: 60,
        primary: left == 0,
    }
}

#[test]
fn a_popup_takes_the_dock_of_the_monitor_its_anchor_is_on() {
    let monitors = [
        monitor(r"\\.\DISPLAY1", 0, 1920),
        monitor(r"\\.\DISPLAY2", 1920, 3840),
    ];
    assert_eq!(monitor_at(&monitors, 100, 10), Some(r"\\.\DISPLAY1"));
    assert_eq!(
        monitor_at(&monitors, 1919, 1079),
        Some(r"\\.\DISPLAY1"),
        "the last pixel"
    );
    assert_eq!(
        monitor_at(&monitors, 1920, 10),
        Some(r"\\.\DISPLAY2"),
        "the right edge is exclusive"
    );
    assert_eq!(monitor_at(&monitors, 3000, 500), Some(r"\\.\DISPLAY2"));
    assert_eq!(
        monitor_at(&monitors, 5000, 10),
        None,
        "off every monitor: the bars' own look"
    );
    assert_eq!(monitor_at(&[], 0, 0), None);
}

#[test]
fn the_loop_translates_messages_only_for_the_text_popup_window() {
    use super::run::translates;
    // No popup is open in a test: no window asks for text, so no message of any window is translated (the bars, the
    // menus, the app window and a null handle keep hearing keys as before).
    assert!(!translates(0));
    assert!(!translates(0x1234));
    assert!(!translates(isize::MAX));
    // The input window of a popup that asks for text (the launcher's field): its messages, and nobody else's.
    crate::popup::text::set_wanting(0x1234, true);
    assert!(translates(0x1234));
    assert!(!translates(0x1235), "another window");
    assert!(!translates(0), "a null handle");
    crate::popup::text::set_wanting(0x1234, false);
    assert!(!translates(0x1234), "the popup stopped asking");
}

#[test]
fn animations_need_windows_and_the_key_and_windows_off_always_wins() {
    use super::layout::motion_on;
    let motion = |animations| dbb_config::Motion {
        animations,
        ..dbb_config::Settings::default().motion
    };
    assert!(
        motion_on(true, &motion(true)),
        "the defaults: animations on"
    );
    assert!(!motion_on(true, &motion(false)), "motion.animations off");
    assert!(!motion_on(false, &motion(true)), "Animation effects off");
    assert!(!motion_on(false, &motion(false)));
}

#[test]
fn a_fatal_exit_is_an_abnormal_one_for_the_guard() {
    use dbb_taskbar::supervise::{Action, Supervisor};
    assert_ne!(EXIT_FATAL, 0);
    assert_ne!(
        EXIT_FATAL, EXIT_RESTART,
        "a restart request is not counted; a stuck start must be"
    );
    assert!(matches!(
        Supervisor::new().on_exit(0, EXIT_FATAL, 60_000),
        Action::Respawn { counted: true, .. }
    ));
}
