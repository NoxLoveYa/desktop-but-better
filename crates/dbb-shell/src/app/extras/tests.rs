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

#[test]
fn a_game_on_another_monitor_stops_the_synthetic_key_of_a_corner() {
    use crate::corners::actions::{plan, Facts, StepKind};
    use dbb_config::CornerAction;

    let monitors = [monitor("A", 0, 1920), monitor("B", 1920, 3840)];
    let screens = screens_of(&monitors, &["A".to_string()]);
    let ctx = corner_context(&screens, 1, true).expect("monitor B exists");
    assert_eq!(ctx.monitor, monitors[1].rect, "the corner's own monitor");
    assert!(ctx.fullscreen, "the game on A counts");
    let facts = Facts {
        launcher_enabled: ctx.launcher_enabled,
        fullscreen: ctx.fullscreen,
        allow_synthetic: true,
        screensaver_configured: false,
    };
    assert_eq!(
        plan(CornerAction::TaskView, &facts),
        [StepKind::TaskView],
        "no Win+Tab fallback"
    );
    assert_eq!(
        plan(CornerAction::ActionCenter, &facts),
        [StepKind::ActionCenter]
    );
}

#[test]
fn no_fullscreen_anywhere_keeps_the_fallback_and_an_unknown_monitor_has_no_context() {
    let monitors = [monitor("A", 0, 1920), monitor("B", 1920, 3840)];
    let screens = screens_of(&monitors, &[]);
    assert!(!corner_context(&screens, 0, true).unwrap().fullscreen);
    assert!(corner_context(&screens, 2, true).is_none());
}
