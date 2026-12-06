use super::*;

#[test]
fn only_follow_with_a_dock_two_monitors_and_no_fullscreen_runs_the_source() {
    let follow = Dock {
        monitor: DockMonitor::Follow,
        ..Dock::default()
    };
    assert!(wanted(&follow, 2, true, false));
    assert!(
        !wanted(&follow, 1, true, false),
        "one monitor: nothing to follow"
    );
    assert!(
        !wanted(&follow, 2, true, true),
        "a fullscreen app pauses it"
    );
    assert!(!wanted(&follow, 2, false, false));
    assert!(!wanted(
        &Dock {
            monitor: DockMonitor::Primary,
            ..follow.clone()
        },
        2,
        true,
        false
    ));
    assert!(!wanted(
        &Dock {
            enabled: false,
            ..follow
        },
        2,
        true,
        false
    ));
}

#[test]
fn the_cursor_script_is_monitor_at_seconds_in_time_order() {
    let steps = parse_script("DISPLAY1@9, DISPLAY2@3").unwrap();
    assert_eq!(
        steps,
        [
            (3, Only::Device("DISPLAY2".into())),
            (9, Only::Device("DISPLAY1".into()))
        ]
    );
    assert_eq!(parse_script("secondary@1").unwrap(), [(1, Only::Secondary)]);
    assert!(parse_script("").is_err());
    assert!(parse_script("DISPLAY2").is_err());
    assert!(parse_script("DISPLAY2@x").is_err());
}

fn m(device: &str, handle: isize, left: i32, primary: bool) -> MonitorDesc {
    MonitorDesc {
        device: device.into(),
        handle,
        rect: crate::bar::Rect {
            left,
            top: 0,
            right: left + 2560,
            bottom: 1440,
        },
        dpi: 96,
        refresh_hz: 60,
        primary,
    }
}

#[test]
fn a_script_moves_the_cursor_from_monitor_to_monitor_through_the_dwell_rule() {
    let monitors = [
        m("\\\\.\\DISPLAY1", 1, 0, true),
        m("\\\\.\\DISPLAY2", 2, -2560, false),
    ];
    let mut f = Follow::new(parse_script("DISPLAY2@0,DISPLAY1@5").unwrap());
    // The dock is on monitor 1; the script puts the cursor on monitor 2.
    assert_eq!(f.dwell.set_home(Some(1)), Wake::None);
    assert_eq!(
        f.on_cursor(&monitors),
        Wake::None,
        "the script has not started"
    );
    f.script_step();
    assert_eq!(f.on_cursor(&monitors), Wake::Arm(DWELL_MS));
    assert!(
        f.script_wait_ms().is_some_and(|ms| ms > 4000),
        "the next step is 5 s after the start"
    );
    f.script_step();
    assert_eq!(
        f.on_cursor(&monitors),
        Wake::Cancel,
        "back on the dock's monitor before the dwell ended"
    );
    assert_eq!(f.script_wait_ms(), None, "the script is done");
}
