use super::*;

fn m(device: &str, left: i32, right: i32, dpi: u32, primary: bool) -> MonitorDesc {
    MonitorDesc {
        device: device.into(),
        handle: left as isize,
        rect: Rect {
            left,
            top: 0,
            right,
            bottom: 1440,
        },
        dpi,
        refresh_hz: 60,
        primary,
    }
}

fn two() -> Vec<MonitorDesc> {
    vec![m("D1", 0, 2560, 96, true), m("D2", -2560, 0, 96, false)]
}

const ALL: Policy = Policy {
    top_bar_enabled: true,
    monitors: Monitors::All,
    dock_enabled: true,
    dock_monitor: DockMonitor::Primary,
};

#[test]
fn the_guard_waits_for_a_bar_unless_the_settings_ask_for_none() {
    let off = Policy {
        top_bar_enabled: false,
        dock_enabled: false,
        ..ALL
    };
    assert!(
        none_wanted(&two(), &off, None),
        "both bars disabled: nothing to wait for"
    );
    assert!(!none_wanted(
        &two(),
        &Policy {
            top_bar_enabled: true,
            ..off
        },
        None
    ));
    assert!(!none_wanted(
        &two(),
        &Policy {
            dock_enabled: true,
            ..off
        },
        None
    ));
    assert!(
        !none_wanted(&[], &off, None),
        "no monitor (none attached, --only-monitor matched nothing): not the user's choice"
    );
    assert!(!none_wanted(&[], &ALL, None));
}

#[test]
fn nothing_changed_means_no_changes_even_when_the_handles_did() {
    let mut new = two();
    new[0].handle = 99;
    assert!(diff(&two(), &new).is_empty());
}

#[test]
fn added_removed_moved_rescaled_and_primary_are_told_apart() {
    let old = two();
    let mut new = two();
    new.push(m("D3", 2560, 5120, 144, false));
    assert_eq!(diff(&old, &new), [Change::Added("D3".into())]);
    assert_eq!(diff(&new, &old), [Change::Removed("D3".into())]);

    let mut moved = two();
    moved[1].rect = Rect {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
    };
    assert_eq!(diff(&old, &moved), [Change::Moved("D2".into())]);

    let mut scaled = two();
    scaled[1].dpi = 144;
    assert_eq!(diff(&old, &scaled), [Change::Rescaled("D2".into())]);

    let mut swapped = two();
    swapped[0].primary = false;
    swapped[1].primary = true;
    assert_eq!(diff(&old, &swapped), [Change::PrimaryChanged("D2".into())]);
}

#[test]
fn a_resolution_change_with_a_new_scale_is_moved_and_rescaled() {
    let mut new = two();
    new[0].rect.right = 1920;
    new[0].dpi = 120;
    assert_eq!(
        diff(&two(), &new),
        [Change::Moved("D1".into()), Change::Rescaled("D1".into())]
    );
}

#[test]
fn the_info_for_a_source_always_has_a_refresh_rate_and_asks_the_system_for_nothing() {
    // What was enumerated is what the source gets, with no call per use.
    let mut desc = m("D9", 0, 100, 96, false);
    desc.refresh_hz = 144;
    assert_eq!(desc.info().refresh_hz, 144);
    // Never 0 (a 0 makes a compositor frame 1000 ms).
    assert_eq!(refresh_or_default(0), dbb_config::ASSUMED_REFRESH_HZ);
    assert_eq!(refresh_or_default(144), 144);
    // A real monitor reports its own rate once, at enumeration.
    for desc in enumerate() {
        assert!(
            desc.refresh_hz > 0 && desc.info().refresh_hz == desc.refresh_hz,
            "{desc:?}"
        );
    }
}

#[test]
fn a_new_refresh_rate_is_a_change_so_the_sources_start_again_for_it() {
    let mut new = two();
    new[1].refresh_hz = 144;
    assert_eq!(diff(&two(), &new), [Change::Refreshed("D2".into())]);
    assert!(diff(&new, &new).is_empty());
}

#[test]
fn hot_plug_order_is_added_then_removed() {
    let old = vec![m("D1", 0, 2560, 96, true), m("D2", -2560, 0, 96, false)];
    let new = vec![m("D1", 0, 2560, 96, true), m("D3", 2560, 5120, 96, false)];
    assert_eq!(
        diff(&old, &new),
        [Change::Added("D3".into()), Change::Removed("D2".into())]
    );
}

#[test]
fn a_top_bar_per_monitor_and_one_dock_on_the_primary() {
    let w = wanted(&two(), &ALL, None);
    assert_eq!(w.top_bars, ["D1", "D2"]);
    assert_eq!(w.docks, ["D1"]);
}

#[test]
fn dock_monitor_all_wants_a_dock_on_every_monitor_and_follow_or_primary_one() {
    let all = Policy {
        dock_monitor: DockMonitor::All,
        ..ALL
    };
    assert_eq!(wanted(&two(), &all, None).docks, ["D1", "D2"]);
    assert_eq!(
        wanted(&two(), &all, Some("D2")).docks,
        ["D1", "D2"],
        "where the dock was does not matter"
    );
    let three = vec![
        m("D1", 0, 2560, 96, true),
        m("D2", -2560, 0, 96, false),
        m("D3", 2560, 5120, 144, false),
    ];
    assert_eq!(
        wanted(&three, &all, None).docks,
        ["D1", "D2", "D3"],
        "hot-plug adds a dock"
    );
    assert_eq!(
        wanted(&[two()[0].clone()], &all, None).docks,
        ["D1"],
        "unplug removes one"
    );
    assert_eq!(
        wanted(
            &two(),
            &Policy {
                dock_enabled: false,
                ..all
            },
            None
        )
        .docks,
        Vec::<String>::new()
    );
    // `--only-monitor` leaves one monitor: one dock.
    assert_eq!(
        wanted(&restrict(two(), Some(&Only::Secondary)), &all, None).docks,
        ["D2"]
    );
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_dock_plan_keeps_moves_creates_and_retires() {
    let plan = |have: &[&str], want: &[&str]| plan_docks(&names(have), &names(want));
    // primary -> all: the dock stays, one is created.
    assert_eq!(
        plan(&["D1"], &["D1", "D2"]),
        DockPlan {
            keep: names(&["D1"]),
            create: names(&["D2"]),
            ..Default::default()
        }
    );
    // all -> primary: the second dock goes (ABM_REMOVE).
    assert_eq!(
        plan(&["D1", "D2"], &["D1"]),
        DockPlan {
            keep: names(&["D1"]),
            retire: names(&["D2"]),
            ..Default::default()
        }
    );
    // follow / a new primary: the one bar only moves and stays registered.
    assert_eq!(
        plan(&["D1"], &["D2"]),
        DockPlan {
            moves: vec![("D1".into(), "D2".into())],
            ..Default::default()
        }
    );
    // all -> follow with the dock on the second monitor: the first bar goes, the second stays.
    assert_eq!(
        plan(&["D1", "D2"], &["D2"]),
        DockPlan {
            keep: names(&["D2"]),
            retire: names(&["D1"]),
            ..Default::default()
        }
    );
    // Nothing changes: nothing to do. No docks wanted: all retire.
    assert_eq!(
        plan(&["D1", "D2"], &["D1", "D2"]),
        DockPlan {
            keep: names(&["D1", "D2"]),
            ..Default::default()
        }
    );
    assert_eq!(
        plan(&["D1", "D2"], &[]),
        DockPlan {
            retire: names(&["D1", "D2"]),
            ..Default::default()
        }
    );
    assert_eq!(
        plan(&[], &["D1", "D2"]),
        DockPlan {
            create: names(&["D1", "D2"]),
            ..Default::default()
        }
    );
}

#[test]
fn the_dock_plan_retires_duplicates_moves_several_and_mixes() {
    let plan = |have: &[&str], want: &[&str]| plan_docks(&names(have), &names(want));
    let moves = |list: &[(&str, &str)]| {
        list.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect::<Vec<_>>()
    };
    // Two bars on one device: one stays, the other retires (no move: the device is wanted).
    assert_eq!(
        plan(&["D1", "D1"], &["D1"]),
        DockPlan {
            keep: names(&["D1"]),
            retire: names(&["D1"]),
            ..Default::default()
        }
    );
    // A duplicate of a device that is not wanted: one takes the wanted device, one retires.
    assert_eq!(
        plan(&["D1", "D1"], &["D2"]),
        DockPlan {
            moves: moves(&[("D1", "D2")]),
            retire: names(&["D1"]),
            ..Default::default()
        }
    );
    // Two moves at once.
    assert_eq!(
        plan(&["D1", "D2"], &["D3", "D4"]),
        DockPlan {
            moves: moves(&[("D1", "D3"), ("D2", "D4")]),
            ..Default::default()
        }
    );
    // Mixed: D1 stays, D2 takes D4's place, D3 retires.
    assert_eq!(
        plan(&["D1", "D2", "D3"], &["D1", "D4"]),
        DockPlan {
            keep: names(&["D1"]),
            moves: moves(&[("D2", "D4")]),
            retire: names(&["D3"]),
            ..Default::default()
        }
    );
    // Mixed with a creation: the one orphan D2 takes D4, D5 is created.
    assert_eq!(
        plan(&["D1", "D2"], &["D1", "D4", "D5"]),
        DockPlan {
            keep: names(&["D1"]),
            moves: moves(&[("D2", "D4")]),
            create: names(&["D5"]),
            ..Default::default()
        }
    );
    // `wanted` in another order than `have`: keep follows `wanted`.
    assert_eq!(
        plan(&["D1", "D2"], &["D2", "D1"]),
        DockPlan {
            keep: names(&["D2", "D1"]),
            ..Default::default()
        }
    );
    assert_eq!(
        plan(&["D1", "D2", "D3"], &["D3", "D4", "D1"]),
        DockPlan {
            keep: names(&["D3", "D1"]),
            moves: moves(&[("D2", "D4")]),
            ..Default::default()
        }
    );
}

#[test]
fn a_dock_that_slides_in_follow_and_switches_to_all_gets_one_dock_per_device() {
    // Follow -> all while the one dock slides away from D1 toward D2: the bar is still on D1 (the slide ends
    // there), so D1 stays and D2 gets a new bar; nothing moves, so nothing registers twice.
    let plan = plan_docks(&names(&["D1"]), &names(&["D1", "D2"]));
    assert_eq!(
        plan,
        DockPlan {
            keep: names(&["D1"]),
            create: names(&["D2"]),
            ..Default::default()
        }
    );
}

#[test]
fn monitors_primary_gives_one_top_bar_and_the_settings_switch_bars_off() {
    let p = Policy {
        monitors: Monitors::Primary,
        ..ALL
    };
    assert_eq!(wanted(&two(), &p, None).top_bars, ["D1"]);
    let off = Policy {
        top_bar_enabled: false,
        dock_enabled: false,
        ..ALL
    };
    assert_eq!(wanted(&two(), &off, None), Wanted::default());
}

#[test]
fn the_dock_of_a_removed_monitor_goes_to_the_primary_monitor() {
    let follow = Policy {
        dock_monitor: DockMonitor::Follow,
        ..ALL
    };
    // Follow keeps the dock where it is while its monitor exists...
    assert_eq!(wanted(&two(), &follow, Some("D2")).docks, ["D2"]);
    // ...and `primary` always puts it on the primary monitor...
    assert_eq!(wanted(&two(), &ALL, Some("D2")).docks, ["D1"]);
    // ...and when its monitor is unplugged it falls back to the primary one.
    let one = vec![m("D1", 0, 2560, 96, true)];
    assert_eq!(wanted(&one, &follow, Some("D2")).docks, ["D1"]);
}

#[test]
fn only_monitor_keeps_one_monitor_and_the_dock_goes_there() {
    let devices = |o: Option<&Only>| {
        restrict(two(), o)
            .into_iter()
            .map(|m| m.device)
            .collect::<Vec<_>>()
    };
    assert_eq!(devices(None), ["D1", "D2"]);
    assert_eq!(devices(Some(&Only::Primary)), ["D1"]);
    assert_eq!(devices(Some(&Only::Secondary)), ["D2"]);
    assert_eq!(devices(Some(&Only::parse("d2"))), ["D2"]);
    assert_eq!(devices(Some(&Only::parse("nope"))), Vec::<String>::new());
    // On the secondary monitor alone the "primary" fallback puts the dock and the one top bar there.
    let w = wanted(&restrict(two(), Some(&Only::Secondary)), &ALL, None);
    assert_eq!(w.top_bars, ["D2"]);
    assert_eq!(w.docks, ["D2"]);
}

#[test]
fn only_monitor_matches_a_full_device_name() {
    let monitors = vec![
        m("\\\\.\\DISPLAY1", 0, 2560, 96, true),
        m("\\\\.\\DISPLAY2", -2560, 0, 96, false),
    ];
    let got = restrict(monitors.clone(), Some(&Only::parse("DISPLAY2")));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].device, "\\\\.\\DISPLAY2");
    assert_eq!(
        restrict(monitors, Some(&Only::parse("\\\\.\\display1")))[0].device,
        "\\\\.\\DISPLAY1"
    );
}

#[test]
fn a_new_primary_takes_the_dock_and_no_monitors_means_no_bars() {
    let mut swapped = two();
    swapped[0].primary = false;
    swapped[1].primary = true;
    assert_eq!(wanted(&swapped, &ALL, Some("D1")).docks, ["D2"]);
    assert_eq!(wanted(&[], &ALL, None), Wanted::default());
}
