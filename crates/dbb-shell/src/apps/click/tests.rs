use super::*;

fn w(hwnd: Hwnd, minimized: bool) -> LiveWindow {
    LiveWindow { hwnd, minimized }
}

/// A plain left click on an app with these windows (most recent first), nothing in front, list mode.
fn input(windows: &[LiveWindow]) -> ClickInput {
    ClickInput {
        button: Button::Left,
        shift: false,
        ctrl: false,
        windows: windows.to_vec(),
        opened: windows.iter().map(|w| w.hwnd).collect(),
        front: None,
        starting: false,
        has_path: true,
        mode: MultiWindowClick::List,
    }
}

fn with(i: ClickInput, f: impl FnOnce(&mut ClickInput)) -> ClickInput {
    let mut i = i;
    f(&mut i);
    i
}

fn activate(hwnd: Hwnd, restore: bool) -> ClickAction {
    ClickAction::Activate { hwnd, restore }
}

fn two() -> Vec<LiveWindow> {
    vec![w(5, false), w(6, false)]
}

// --- the table, one test per row -------------------------------------------------------------------------------------

#[test]
fn row_1_ctrl_shift_click_with_a_path_starts_it_as_administrator() {
    for windows in [vec![], vec![w(5, false)], two()] {
        let i = with(input(&windows), |i| {
            i.ctrl = true;
            i.shift = true;
        });
        assert_eq!(decide(&i), ClickAction::LaunchElevated);
    }
}

#[test]
fn row_2_ctrl_shift_click_without_a_path_is_ignored() {
    let i = with(input(&two()), |i| {
        i.ctrl = true;
        i.shift = true;
        i.has_path = false;
    });
    assert_eq!(decide(&i), ClickAction::Ignore);
}

#[test]
fn row_3_middle_click_and_shift_click_start_a_new_instance() {
    for windows in [vec![], vec![w(5, false)], two()] {
        for starting in [false, true] {
            let middle = with(input(&windows), |i| {
                i.button = Button::Middle;
                i.starting = starting;
            });
            assert_eq!(decide(&middle), ClickAction::Launch);
            let shift = with(input(&windows), |i| {
                i.shift = true;
                i.starting = starting;
            });
            assert_eq!(decide(&shift), ClickAction::Launch);
        }
    }
    // A middle click does not turn into an elevated start with the keys held.
    let i = with(input(&[]), |i| {
        i.button = Button::Middle;
        i.ctrl = true;
        i.shift = true;
    });
    assert_eq!(decide(&i), ClickAction::Launch);
}

#[test]
fn row_4_a_click_while_starting_with_no_window_is_ignored() {
    for ctrl in [false, true] {
        let i = with(input(&[]), |i| {
            i.starting = true;
            i.ctrl = ctrl;
        });
        assert_eq!(decide(&i), ClickAction::Ignore);
    }
}

#[test]
fn row_5_a_click_on_an_app_with_no_window_starts_it() {
    for ctrl in [false, true] {
        let i = with(input(&[]), |i| i.ctrl = ctrl);
        assert_eq!(decide(&i), ClickAction::Launch);
    }
}

#[test]
fn row_6_ctrl_click_goes_to_the_window_after_the_front_one_in_opening_order() {
    let i = with(input(&[w(7, false), w(5, false), w(6, false)]), |i| {
        i.ctrl = true;
        i.opened = vec![5, 6, 7];
        i.front = Some(5);
    });
    assert_eq!(decide(&i), activate(6, false));
    // The next one may be minimised: it is restored.
    let i = with(input(&[w(5, false), w(6, true)]), |i| {
        i.ctrl = true;
        i.front = Some(5);
    });
    assert_eq!(decide(&i), activate(6, true));
}

#[test]
fn row_6_ctrl_click_wraps_from_the_last_opened_window_to_the_first() {
    let i = with(input(&[w(7, false), w(5, false), w(6, false)]), |i| {
        i.ctrl = true;
        i.opened = vec![5, 6, 7];
        i.front = Some(7);
    });
    assert_eq!(decide(&i), activate(5, false));
}

#[test]
fn row_7_ctrl_click_with_no_window_in_front_takes_the_most_recent() {
    let i = with(input(&[w(6, true), w(5, false)]), |i| i.ctrl = true);
    assert_eq!(decide(&i), activate(6, true));
}

#[test]
fn row_8_a_click_on_the_one_window_in_front_minimises_it() {
    for ctrl in [false, true] {
        let i = with(input(&[w(5, false)]), |i| {
            i.front = Some(5);
            i.ctrl = ctrl;
        });
        assert_eq!(decide(&i), ClickAction::Minimize(5));
    }
}

#[test]
fn row_9_a_click_on_the_one_window_otherwise_activates_it() {
    for ctrl in [false, true] {
        // Behind.
        let behind = with(input(&[w(5, false)]), |i| i.ctrl = ctrl);
        assert_eq!(decide(&behind), activate(5, false));
        // Minimised: restored (a stale "front" does not minimise it again).
        let minimised = with(input(&[w(5, true)]), |i| {
            i.ctrl = ctrl;
            i.front = Some(5);
        });
        assert_eq!(decide(&minimised), activate(5, true));
        // While starting: the existing window comes forward.
        let starting = with(input(&[w(5, false)]), |i| {
            i.ctrl = ctrl;
            i.starting = true;
        });
        assert_eq!(decide(&starting), activate(5, false));
    }
}

#[test]
fn row_10_several_windows_open_the_list_in_list_mode() {
    let i = with(input(&two()), |i| i.front = Some(6));
    assert_eq!(
        decide(&i),
        ClickAction::OpenList {
            windows: two(),
            front: Some(6)
        }
    );
    // Also with nothing in front.
    assert_eq!(
        decide(&input(&two())),
        ClickAction::OpenList {
            windows: two(),
            front: None
        }
    );
}

#[test]
fn row_11_recent_mode_minimises_the_open_windows_of_the_app_in_front() {
    let i = with(input(&[w(5, false), w(6, true), w(7, false)]), |i| {
        i.mode = MultiWindowClick::Recent;
        i.front = Some(5);
    });
    assert_eq!(decide(&i), ClickAction::MinimizeAll(vec![5, 7]));
}

#[test]
fn row_12_recent_mode_activates_the_most_recent_window_otherwise() {
    let behind = with(input(&[w(5, false), w(6, false)]), |i| {
        i.mode = MultiWindowClick::Recent
    });
    assert_eq!(decide(&behind), activate(5, false));
    let minimised = with(input(&[w(5, true), w(6, false)]), |i| {
        i.mode = MultiWindowClick::Recent
    });
    assert_eq!(decide(&minimised), activate(5, true));
    // In front with everything minimised: restored instead.
    let all_minimised = with(input(&[w(5, true), w(6, true)]), |i| {
        i.mode = MultiWindowClick::Recent;
        i.front = Some(5);
    });
    assert_eq!(decide(&all_minimised), activate(5, true));
}

// --- the rest ----------------------------------------------------------------------------------------------------------

/// The behaviour before the list: `recent` reproduces the old `click_action` rules, whose tests were these.
#[test]
fn recent_mode_reproduces_the_old_rules() {
    let recent = |windows: &[LiveWindow], front: Option<Hwnd>, starting: bool| {
        decide(&with(input(windows), |i| {
            i.mode = MultiWindowClick::Recent;
            i.front = front;
            i.starting = starting;
        }))
    };
    assert_eq!(recent(&[], None, false), ClickAction::Launch);
    assert_eq!(recent(&[], None, true), ClickAction::Ignore);
    assert_eq!(recent(&[], Some(9), false), ClickAction::Launch);
    assert_eq!(
        recent(&[w(5, false), w(6, false)], None, false),
        activate(5, false)
    );
    assert_eq!(
        recent(&[w(5, true), w(6, false)], None, false),
        activate(5, true)
    );
    assert_eq!(
        recent(&[w(5, false), w(6, true), w(7, false)], Some(5), false),
        ClickAction::MinimizeAll(vec![5, 7])
    );
    assert_eq!(
        recent(&[w(5, true), w(6, true)], Some(5), false),
        activate(5, true)
    );
    assert_eq!(recent(&[w(5, false)], None, true), activate(5, false));
    // One window in front: the old rule minimised "all" of one; now it is the single-window row.
    assert_eq!(
        recent(&[w(5, false)], Some(5), false),
        ClickAction::Minimize(5)
    );
}

fn info(hwnd: Hwnd, opened: u64) -> WindowInfo {
    WindowInfo {
        hwnd,
        title: String::new(),
        monitor: String::new(),
        minimized: false,
        attention: false,
        foreground: false,
        opened,
    }
}

fn live() -> focus::Live {
    focus::Live {
        alive: true,
        visible: true,
        cloaked: false,
        minimized: false,
    }
}

#[test]
fn dead_hidden_and_cloaked_windows_are_dropped_before_the_table() {
    // Most recent first: 1 dead, 2 hidden, 3 cloaked, 4 minimised, 5 fine.
    let infos = [info(1, 1), info(2, 2), info(3, 3), info(4, 4), info(5, 5)];
    let probe = |h: Hwnd| match h {
        1 => focus::Live::default(),
        2 => focus::Live {
            visible: false,
            ..live()
        },
        3 => focus::Live {
            cloaked: true,
            ..live()
        },
        4 => focus::Live {
            minimized: true,
            ..live()
        },
        _ => live(),
    };
    let (windows, opened, front) = settle(&infos, probe, 3);
    assert_eq!(windows, [w(4, true), w(5, false)]);
    assert_eq!(opened, [4, 5]);
    assert_eq!(front, None, "a cloaked window is never in front");
}

#[test]
fn one_live_window_left_after_the_drop_follows_the_single_window_rows() {
    let infos = [info(1, 1), info(2, 2)];
    let probe = |h: Hwnd| {
        if h == 1 {
            focus::Live::default()
        } else {
            live()
        }
    };
    let (windows, opened, front) = settle(&infos, probe, 2);
    let i = ClickInput {
        windows,
        opened,
        front,
        ..input(&[])
    };
    assert_eq!(decide(&i), ClickAction::Minimize(2));
}

#[test]
fn all_windows_gone_means_the_app_is_not_running() {
    let (windows, opened, front) = settle(&[info(1, 1)], |_| focus::Live::default(), 1);
    assert!(windows.is_empty() && opened.is_empty() && front.is_none());
}

#[test]
fn opening_order_is_kept_apart_from_recency() {
    let infos = [info(7, 3), info(5, 1), info(6, 2)];
    let (windows, opened, _) = settle(&infos, |_| live(), 0);
    assert_eq!(
        windows.iter().map(|w| w.hwnd).collect::<Vec<_>>(),
        [7, 5, 6]
    );
    assert_eq!(opened, [5, 6, 7]);
}

#[test]
fn a_dialog_in_front_counts_as_its_owner_in_front() {
    const OWNER: Hwnd = 5;
    const DIALOG: Hwnd = 50;
    let root_of = |h: Hwnd| if h == DIALOG { OWNER } else { h };
    let infos = [info(OWNER, 1)];
    let front_root = focus::front_of(DIALOG, root_of);
    let (windows, opened, front) = settle(&infos, |_| live(), front_root);
    assert_eq!(front, Some(OWNER));
    // So the click on the one window minimises it instead of activating it.
    let i = ClickInput {
        windows,
        opened,
        front,
        ..input(&[])
    };
    assert_eq!(decide(&i), ClickAction::Minimize(OWNER));
    // A foreground window of another app is no app window.
    let (_, _, other) = settle(&infos, |_| live(), focus::front_of(77, root_of));
    assert_eq!(other, None);
}
