use super::*;
use crate::bar::Rect;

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
fn the_corner_screens_follow_the_monitors_in_order_with_their_fullscreen_state() {
    let monitors = [monitor("A", 0, 1920), monitor("B", 1920, 3840)];
    let screens = screens_of(&monitors, &["B".to_string()]);
    assert_eq!(screens.len(), 2);
    assert_eq!(screens[0].rect, monitors[0].rect);
    assert!(!screens[0].fullscreen);
    assert_eq!(screens[1].rect, monitors[1].rect);
    assert!(screens[1].fullscreen);
}

#[test]
fn no_monitor_means_no_screen() {
    assert!(screens_of(&[], &["A".to_string()]).is_empty());
}

#[test]
fn ole_that_never_started_is_not_ended() {
    // `end_ole(false)` does nothing (it must not call `OleUninitialize` for an `OleInitialize` that failed).
    end_ole(false);
}
