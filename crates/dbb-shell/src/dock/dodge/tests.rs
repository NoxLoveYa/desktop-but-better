use super::*;

fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
    Rect {
        left: l,
        top: t,
        right: rr,
        bottom: b,
    }
}

/// A 2560x1440 monitor at the origin and the glass of its dock at rest (a pill near the bottom edge).
const GLASS: Rect = Rect {
    left: 900,
    top: 1290,
    right: 1660,
    bottom: 1400,
};

fn app(frame: Rect) -> Facts<'static> {
    Facts {
        ours: false,
        on_screen: true,
        class: "Chrome_WidgetWin_1",
        frame: Some(frame),
        owner: None,
    }
}

/// A dialog (`frame`) of an app window (`owner`, on screen or not).
fn dialog(frame: Rect, owner: Rect, on_screen: bool) -> Facts<'static> {
    Facts {
        owner: Some(Shown {
            on_screen,
            frame: Some(owner),
        }),
        ..app(frame)
    }
}

/// The monitor of `GLASS`, and a monitor left of it (B) and one right of it (C), each with the glass of its dock.
const MON_A: Rect = Rect {
    left: 0,
    top: 0,
    right: 2560,
    bottom: 1440,
};
const MON_B: Rect = Rect {
    left: -2560,
    top: 0,
    right: 0,
    bottom: 1440,
};
const MON_C: Rect = Rect {
    left: 2560,
    top: 0,
    right: 5120,
    bottom: 1440,
};
const GLASS_B: Rect = Rect {
    left: -1660,
    top: 1290,
    right: -900,
    bottom: 1400,
};
const GLASS_C: Rect = Rect {
    left: 3460,
    top: 1290,
    right: 4220,
    bottom: 1400,
};

/// The verdict for the dock of monitor A when only the foreground window is known.
fn verdict(f: Facts) -> Option<bool> {
    judge(&assemble(&f, Vec::new()), GLASS, MON_A)
}

fn behind(monitor: Rect, frame: Rect) -> Behind {
    Behind { monitor, frame }
}

fn start(frame: Rect) -> Facts<'static> {
    Facts {
        class: "Windows.UI.Core.CoreWindow",
        ..app(frame)
    }
}

fn desktop() -> Facts<'static> {
    Facts {
        class: "Progman",
        ..app(r(-2560, 0, 2560, 1440))
    }
}

#[test]
fn a_focused_window_over_the_dock_hides_it() {
    assert_eq!(verdict(app(r(0, 0, 2560, 1440))), Some(true), "maximised");
    assert_eq!(
        verdict(app(r(800, 1000, 1800, 1350))),
        Some(true),
        "a floating window over the glass"
    );
    assert_eq!(
        verdict(app(r(1600, 1390, 2000, 1440))),
        Some(true),
        "only the corner of the glass"
    );
}

#[test]
fn a_focused_window_that_misses_the_glass_leaves_it_visible() {
    assert_eq!(
        verdict(app(r(0, 0, 2560, 1280))),
        Some(false),
        "ends above the glass"
    );
    assert_eq!(
        verdict(app(r(0, 1000, 900, 1440))),
        Some(false),
        "touches the glass edge only"
    );
    assert_eq!(
        verdict(app(r(1660, 1000, 2560, 1440))),
        Some(false),
        "beside it"
    );
    // The invisible resize border is not in the frame bounds: a window whose visible frame ends above the glass.
    assert_eq!(verdict(app(r(0, 0, 2560, 1290))), Some(false));
}

#[test]
fn a_focused_window_on_the_other_monitor_with_nothing_behind_leaves_it_visible() {
    assert_eq!(verdict(app(r(-2560, 0, 0, 1440))), Some(false));
    assert_eq!(verdict(app(r(2560, 0, 5120, 1440))), Some(false));
}

#[test]
fn a_window_that_spans_both_monitors_counts_for_the_dock_it_touches() {
    let f = Fronts::window(r(-1000, 0, 1000, 1440));
    assert_eq!(verdict(app(r(-1000, 0, 1000, 1440))), Some(true));
    assert_eq!(judge(&f, r(-1500, 1290, -500, 1400), MON_B), Some(true));
    assert_eq!(judge(&f, r(2000, 1290, 2500, 1400), MON_A), Some(false));
}

#[test]
fn a_hidden_dock_stays_hidden_while_its_app_is_maximised_and_the_focus_is_on_the_other_monitor() {
    // The owner's report: focus on B (maximised app), the app on A is still maximised (A's front, not focused).
    let fronts = Fronts {
        behind: vec![behind(MON_A, MON_A), behind(MON_B, MON_B)],
        ..Fronts::window(MON_B)
    };
    assert_eq!(
        judge(&fronts, GLASS, MON_A),
        Some(true),
        "dock A stays hidden"
    );
    assert_eq!(
        judge(&fronts, GLASS_B, MON_B),
        Some(true),
        "dock B: judged by its focused window"
    );
    // B's focused window is small and misses the glass: dock B shows, A is still covered.
    let small = Fronts {
        behind: fronts.behind.clone(),
        ..Fronts::window(r(-2000, 100, -1000, 800))
    };
    assert_eq!(judge(&small, GLASS_B, MON_B), Some(false));
    assert_eq!(judge(&small, GLASS, MON_A), Some(true));
    // A's front is a window that misses the glass: dock A shows.
    let above = Fronts {
        behind: vec![behind(MON_A, r(0, 0, 2560, 1280))],
        ..Fronts::window(MON_B)
    };
    assert_eq!(judge(&above, GLASS, MON_A), Some(false));
}

#[test]
fn the_desktop_focused_on_one_monitor_leaves_the_other_dock_to_its_own_front_window() {
    // Desktop (or its icons) focused with B's dock covered by a maximised app and A's desktop in view.
    let f = assemble(&desktop(), vec![behind(MON_B, MON_B)]);
    assert_eq!(
        f.clear_at, None,
        "the desktop windows span every monitor: no place"
    );
    assert_eq!(
        judge(&f, GLASS, MON_A),
        Some(false),
        "A: nothing in front, shown"
    );
    assert_eq!(
        judge(&f, GLASS_B, MON_B),
        Some(true),
        "B: its app is still maximised"
    );
}

#[test]
fn start_focused_on_one_monitor_shows_that_dock_and_not_the_others() {
    // The Start flyout is on A while A and B both have a maximised app.
    let flyout = start(r(800, 300, 1800, 1300));
    let f = assemble(&flyout, vec![behind(MON_A, MON_A), behind(MON_B, MON_B)]);
    assert_eq!(f.foreground, Front::Clear);
    assert_eq!(f.clear_at, Some(r(800, 300, 1800, 1300)));
    assert_eq!(
        judge(&f, GLASS, MON_A),
        Some(false),
        "Start on A: dock A visible although A's app is maximised"
    );
    assert_eq!(judge(&f, GLASS_B, MON_B), Some(true), "B: still covered");
}

#[test]
fn a_front_window_that_is_minimised_or_closed_reveals_the_dock() {
    // The fronts are read again after the minimise or close: the window is no longer among them.
    let gone = Fronts {
        behind: Vec::new(),
        ..Fronts::window(MON_B)
    };
    assert_eq!(judge(&gone, GLASS, MON_A), Some(false));
    // The foreground window itself minimised on A: it says nothing, A's next window decides.
    let f = assemble(
        &Facts {
            on_screen: false,
            ..app(MON_A)
        },
        vec![behind(MON_A, r(0, 0, 800, 600))],
    );
    assert_eq!(f.foreground, Front::Clear);
    assert_eq!(judge(&f, GLASS, MON_A), Some(false));
    let still = assemble(
        &Facts {
            on_screen: false,
            ..app(MON_A)
        },
        vec![behind(MON_A, MON_A)],
    );
    assert_eq!(
        judge(&still, GLASS, MON_A),
        Some(true),
        "another maximised window below it keeps the dock hidden"
    );
}

#[test]
fn a_dialog_on_the_focused_monitor_covers_through_its_owner_on_another() {
    // A dialog on B owned by the app maximised on A: dock A is judged by the owner, dock B by the dialog.
    let f = assemble(&dialog(r(-1800, 300, -800, 900), MON_A, true), Vec::new());
    assert_eq!(judge(&f, GLASS, MON_A), Some(true));
    assert_eq!(judge(&f, GLASS_B, MON_B), Some(false));
}

#[test]
fn with_a_dock_on_every_monitor_each_one_is_judged_against_the_front_window_of_its_own_monitor() {
    // Three monitors B | A | C; the focus is maximised on B; A has a maximised app behind it, C has none.
    let fronts = Fronts {
        behind: vec![behind(MON_A, MON_A)],
        ..Fronts::window(MON_B)
    };
    assert_eq!(
        judge(&fronts, GLASS, MON_A),
        Some(true),
        "A: its maximised app"
    );
    assert_eq!(
        judge(&fronts, GLASS_B, MON_B),
        Some(true),
        "B: the focused window"
    );
    assert_eq!(
        judge(&fronts, GLASS_C, MON_C),
        Some(false),
        "C: nothing in front"
    );
    // Focus on C, a floating window that misses the glass; A and B keep their covers.
    let fronts = Fronts {
        behind: vec![behind(MON_A, MON_A), behind(MON_B, MON_B)],
        ..Fronts::window(r(3000, 100, 4000, 800))
    };
    assert_eq!(judge(&fronts, GLASS, MON_A), Some(true));
    assert_eq!(judge(&fronts, GLASS_B, MON_B), Some(true));
    assert_eq!(judge(&fronts, GLASS_C, MON_C), Some(false));
}

#[test]
fn a_window_of_ours_or_nothing_known_says_nothing_to_any_dock() {
    let ours = Fronts {
        behind: vec![behind(MON_A, MON_A)],
        ..Fronts::of(Front::Keep)
    };
    assert_eq!(judge(&ours, GLASS, MON_A), None);
    assert_eq!(judge(&Fronts::default(), GLASS_B, MON_B), None);
}

#[test]
fn a_small_always_on_top_window_does_not_make_the_dock_show() {
    // A picture-in-picture window on A that misses the glass sits above the maximised app, focus on B. The front of A
    // is the app that was last active there (the apps model), not the top of the z-order: dock A stays hidden.
    let fronts = Fronts {
        behind: vec![behind(MON_A, MON_A)],
        ..Fronts::window(r(-2000, 100, -1000, 800))
    };
    assert_eq!(judge(&fronts, GLASS, MON_A), Some(true));
    // The same when the focus is on a window of the desktop or on the Start flyout of the other monitor.
    let f = assemble(
        &start(r(-1800, 300, -800, 1300)),
        vec![behind(MON_A, MON_A)],
    );
    assert_eq!(judge(&f, GLASS, MON_A), Some(true));
}

#[test]
fn windows_behind_the_dock_do_not_matter_only_the_focused_one_is_judged() {
    // Other, inactive windows are never read: a focused window above the glass is all the rule sees.
    assert_eq!(verdict(app(r(100, 100, 700, 600))), Some(false));
}

#[test]
fn the_desktop_start_and_the_shell_never_cover() {
    for class in [
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "Windows.UI.Core.CoreWindow",
        "TopLevelWindowForOverflowXamlIsland",
        "NotifyIconOverflowWindow",
    ] {
        let f = Facts {
            class,
            ..app(r(0, 0, 2560, 1440))
        };
        assert_eq!(classify(&f), Front::Clear, "{class}");
        assert_eq!(
            verdict(f),
            Some(false),
            "{class}: fullscreen-sized and still no cover"
        );
    }
}

#[test]
fn the_new_shell_surfaces_never_cover_either() {
    for class in [
        "ControlCenterWindow",
        "Shell_InputSwitchTopLevelWindow",
        "ForegroundStaging",
    ] {
        assert_eq!(
            classify(&Facts {
                class,
                ..app(r(0, 0, 2560, 1440))
            }),
            Front::Clear,
            "{class}"
        );
    }
}

#[test]
fn alt_tab_and_task_view_keep_the_state() {
    for class in [
        "XamlExplorerHostIslandWindow",
        "MultitaskingViewFrame",
        "TaskSwitcherWnd",
    ] {
        let f = Facts {
            class,
            ..app(r(0, 0, 2560, 1440))
        };
        assert_eq!(classify(&f), Front::Keep, "{class}");
        assert_eq!(
            verdict(f),
            None,
            "{class}: the dock does not move while switching"
        );
    }
}

#[test]
fn a_dialog_of_a_maximised_app_keeps_the_dock_down() {
    // A small dialog above the glass, owned by a maximised window: covered through the owner.
    let f = dialog(r(900, 300, 1700, 900), r(0, 0, 2560, 1440), true);
    assert_eq!(
        classify(&f),
        Front::Window {
            frame: r(900, 300, 1700, 900),
            owner: Some(r(0, 0, 2560, 1440))
        }
    );
    assert_eq!(verdict(f), Some(true));
    // The dialog itself over the glass counts when its owner is elsewhere.
    assert_eq!(
        verdict(dialog(r(800, 1000, 1800, 1350), r(0, 0, 500, 500), true)),
        Some(true)
    );
    // Neither touches the glass: shown.
    assert_eq!(
        verdict(dialog(r(900, 300, 1700, 900), r(0, 0, 2560, 1280), true)),
        Some(false)
    );
}

#[test]
fn an_owner_that_is_not_on_screen_does_not_count() {
    // A dialog whose owner is minimised or hidden: only the dialog is judged.
    let f = dialog(r(900, 300, 1700, 900), r(0, 0, 2560, 1440), false);
    assert_eq!(classify(&f), Front::window(r(900, 300, 1700, 900)));
    assert_eq!(verdict(f), Some(false));
    // An owner without a frame is no owner.
    let f = Facts {
        owner: Some(Shown {
            on_screen: true,
            frame: None,
        }),
        ..app(r(900, 300, 1700, 900))
    };
    assert_eq!(classify(&f), Front::window(r(900, 300, 1700, 900)));
}

#[test]
fn a_minimised_hidden_or_cloaked_window_does_not_cover() {
    let f = Facts {
        on_screen: false,
        ..app(r(0, 0, 2560, 1440))
    };
    assert_eq!(classify(&f), Front::Clear);
    assert_eq!(verdict(f), Some(false));
}

#[test]
fn our_own_window_or_no_window_keeps_the_state() {
    let ours = Facts {
        ours: true,
        ..app(r(0, 0, 2560, 1440))
    };
    assert_eq!(classify(&ours), Front::Keep);
    assert_eq!(verdict(ours), None);
    // A window of ours is ours even when it is hidden or has a shell class.
    assert_eq!(
        classify(&Facts {
            ours: true,
            on_screen: false,
            ..app(GLASS)
        }),
        Front::Keep
    );
    // A window that is gone has no frame.
    assert_eq!(
        classify(&Facts {
            frame: None,
            ..app(GLASS)
        }),
        Front::Keep
    );
    assert_eq!(
        classify(&Facts {
            ours: true,
            class: "XamlExplorerHostIslandWindow",
            ..app(GLASS)
        }),
        Front::Keep
    );
    assert_eq!(
        judge(&Fronts::default(), GLASS, MON_A),
        None,
        "nothing read yet"
    );
}

#[test]
fn a_frame_without_area_covers_nothing() {
    assert_eq!(verdict(app(r(1000, 1300, 1000, 1300))), Some(false));
}
