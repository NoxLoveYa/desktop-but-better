use super::*;

const D1: &str = "\\\\.\\DISPLAY1";
const D2: &str = "\\\\.\\DISPLAY2";

fn id(s: &str) -> AppId {
    AppId::from_path(s).unwrap()
}

fn facts(app: &str, title: &str, monitor: &str) -> Facts {
    Facts {
        id: id(app),
        title: title.into(),
        monitor: Some(monitor.into()),
        minimized: false,
    }
}

fn seen(m: &mut Model, h: Hwnd, app: &str, title: &str, monitor: &str) -> Delta {
    m.apply(
        Event::Seen {
            hwnd: h,
            facts: Some(facts(app, title, monitor)),
        },
        0,
    )
}

fn ids(m: &Model) -> Vec<AppId> {
    m.apps().into_iter().map(|a| a.id).collect()
}

fn base() -> Candidate {
    Candidate {
        visible: true,
        class: "Notepad".into(),
        ..Default::default()
    }
}

#[test]
fn the_taskbar_button_rule() {
    assert!(base().counts());
    assert!(!Candidate {
        visible: false,
        ..base()
    }
    .counts());
    assert!(!Candidate {
        owned: true,
        ..base()
    }
    .counts());
    assert!(Candidate {
        owned: true,
        appwindow: true,
        ..base()
    }
    .counts());
    assert!(!Candidate {
        toolwindow: true,
        ..base()
    }
    .counts());
    assert!(Candidate {
        toolwindow: true,
        appwindow: true,
        ..base()
    }
    .counts());
    assert!(!Candidate {
        noactivate: true,
        ..base()
    }
    .counts());
    assert!(!Candidate {
        cloaked: true,
        ..base()
    }
    .counts());
    assert!(!Candidate {
        cloaked: true,
        appwindow: true,
        ..base()
    }
    .counts());
    assert!(!Candidate {
        ours: true,
        ..base()
    }
    .counts());
    for class in SHELL_CLASSES {
        assert!(
            !Candidate {
                class: class.into(),
                ..base()
            }
            .counts(),
            "{class}"
        );
    }
}

#[test]
fn a_shell_host_corewindow_never_counts_even_when_uncloaked_or_appwindow() {
    // Start / Search / ShellExperienceHost while open: visible, uncloaked, unowned.
    let host = Candidate {
        class: "Windows.UI.Core.CoreWindow".into(),
        ..base()
    };
    assert!(!host.counts());
    assert!(!Candidate {
        appwindow: true,
        ..host.clone()
    }
    .counts());
    // The same window cloaked again (Start closed) does not count either.
    assert!(!Candidate {
        cloaked: true,
        ..host
    }
    .counts());
    // A UWP app's window is its frame.
    assert!(Candidate {
        class: "ApplicationFrameWindow".into(),
        ..base()
    }
    .counts());
}

#[test]
fn windows_of_one_identity_form_one_app_most_recent_first() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "one", D1);
    seen(&mut m, 2, "c:\\a.exe", "two", D1);
    seen(&mut m, 3, "c:\\b.exe", "other", D1);
    m.apply(Event::Activated(2), 0);
    let apps = m.apps();
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0].id, id("c:\\a.exe"));
    assert_eq!(
        apps[0].windows.iter().map(|w| w.hwnd).collect::<Vec<_>>(),
        vec![2, 1]
    );
    assert_eq!(apps[1].windows.len(), 1);
}

#[test]
fn the_app_order_is_first_seen_and_ignores_activation() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "", D1);
    seen(&mut m, 2, "c:\\b.exe", "", D1);
    seen(&mut m, 3, "c:\\c.exe", "", D1);
    m.apply(Event::Activated(3), 0);
    m.apply(Event::Activated(2), 0);
    assert_eq!(
        ids(&m),
        vec![id("c:\\a.exe"), id("c:\\b.exe"), id("c:\\c.exe")]
    );
}

#[test]
fn the_last_window_ends_the_app_and_a_return_goes_to_the_end() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "", D1);
    seen(&mut m, 2, "c:\\b.exe", "", D1);
    let d = m.apply(Event::Destroyed(1), 0);
    assert!(d.dock);
    assert_eq!(ids(&m), vec![id("c:\\b.exe")]);
    seen(&mut m, 3, "c:\\a.exe", "", D1);
    assert_eq!(ids(&m), vec![id("c:\\b.exe"), id("c:\\a.exe")]);
}

#[test]
fn foreground_follows_activation_and_clears_for_windows_we_do_not_track() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "", D1);
    seen(&mut m, 2, "c:\\b.exe", "", D1);
    assert_eq!(m.foreground(), None);
    let d = m.apply(Event::Activated(2), 0);
    assert!(d.dock);
    assert_eq!(m.foreground(), Some(2));
    assert_eq!(m.foreground_app(), Some(&id("c:\\b.exe")));
    assert_eq!(m.apps().iter().filter(|a| a.foreground).count(), 1);
    // Same window again: nothing changes.
    assert!(!m.apply(Event::Activated(2), 0).any());
    // The desktop, or one of our windows.
    assert!(m.apply(Event::Activated(99), 0).dock);
    assert_eq!(m.foreground(), None);
    m.apply(Event::Activated(1), 0);
    m.apply(Event::Destroyed(1), 0);
    assert_eq!(m.foreground(), None);
}

#[test]
fn a_flash_is_attention_until_the_window_is_activated() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "", D1);
    seen(&mut m, 2, "c:\\b.exe", "", D1);
    m.apply(Event::Activated(1), 0);
    // The foreground window does not flash.
    assert!(!m.apply(Event::Flash(1), 0).any());
    assert!(m.apply(Event::Flash(2), 0).dock);
    assert!(m.app(&id("c:\\b.exe")).unwrap().attention);
    assert!(!m.app(&id("c:\\a.exe")).unwrap().attention);
    m.apply(Event::Activated(2), 0);
    assert!(!m.app(&id("c:\\b.exe")).unwrap().attention);
    // An unknown window cannot flash.
    assert!(!m.apply(Event::Flash(7), 0).any());
}

#[test]
fn attention_of_a_second_window_survives_until_that_window_is_activated() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "", D1);
    seen(&mut m, 2, "c:\\a.exe", "", D1);
    m.apply(Event::Activated(1), 0);
    m.apply(Event::Flash(2), 0);
    assert!(m.app(&id("c:\\a.exe")).unwrap().attention);
    m.apply(Event::Destroyed(2), 0);
    assert!(!m.app(&id("c:\\a.exe")).unwrap().attention);
}

#[test]
fn the_front_windows_are_one_per_monitor() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "a", D1);
    seen(&mut m, 2, "c:\\b.exe", "b", D1);
    seen(&mut m, 3, "c:\\c.exe", "c", D2);
    m.apply(Event::Activated(2), 0);
    let mut fronts = m.front_windows();
    fronts.sort_unstable();
    assert_eq!(fronts, [2, 3]);
    assert!(Model::new().front_windows().is_empty());
}

#[test]
fn the_windows_of_a_monitor_come_in_activation_order_without_the_minimised_ones() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "a", D1);
    seen(&mut m, 2, "c:\\b.exe", "b", D1);
    seen(&mut m, 3, "c:\\c.exe", "c", D2);
    seen(&mut m, 4, "c:\\d.exe", "d", D1);
    for h in [1, 2, 4] {
        m.apply(Event::Activated(h), 0);
    }
    assert_eq!(m.windows_on(D1), [4, 2, 1]);
    assert_eq!(
        m.windows_on(D1).first().copied(),
        m.front_on(D1).map(|f| f.hwnd),
        "the first is the front window"
    );
    m.apply(
        Event::Minimized {
            hwnd: 4,
            minimized: true,
        },
        0,
    );
    assert_eq!(m.windows_on(D1), [2, 1]);
    assert_eq!(m.windows_on(D2), [3]);
    assert!(m.windows_on("\\\\.\\DISPLAY9").is_empty());
}

#[test]
fn a_title_change_reaches_the_front_only_when_the_window_is_the_front_one() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "old", D1);
    seen(&mut m, 2, "c:\\b.exe", "b", D1);
    m.apply(Event::Activated(1), 0);
    let d = m.apply(
        Event::Title {
            hwnd: 2,
            title: "b2".into(),
        },
        0,
    );
    assert_eq!(
        d,
        Delta {
            dock: false,
            front: false
        }
    );
    let d = m.apply(
        Event::Title {
            hwnd: 1,
            title: "new".into(),
        },
        0,
    );
    assert_eq!(
        d,
        Delta {
            dock: false,
            front: true
        }
    );
    assert_eq!(m.front_on(D1).unwrap().title, "new");
    assert_eq!(m.app(&id("c:\\b.exe")).unwrap().windows[0].title, "b2");
    // A title of a window we do not track is ignored.
    assert!(!m
        .apply(
            Event::Title {
                hwnd: 9,
                title: "x".into()
            },
            0
        )
        .any());
}

#[test]
fn each_monitor_has_its_own_front_app() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "a", D1);
    seen(&mut m, 2, "c:\\b.exe", "b", D2);
    seen(&mut m, 3, "c:\\c.exe", "c", D1);
    m.apply(Event::Activated(2), 0);
    m.apply(Event::Activated(1), 0);
    assert_eq!(m.front_on(D1).unwrap().app, id("c:\\a.exe"));
    assert_eq!(m.front_on(D2).unwrap().app, id("c:\\b.exe"));
    assert_eq!(m.front_on("\\\\.\\DISPLAY9"), None);
    // Activating on one monitor leaves the other one's front alone.
    let d = m.apply(Event::Activated(3), 0);
    assert!(d.front);
    assert_eq!(m.front_on(D1).unwrap().app, id("c:\\c.exe"));
    assert_eq!(m.front_on(D2).unwrap().app, id("c:\\b.exe"));
}

#[test]
fn a_window_that_never_had_the_focus_is_not_the_front_of_its_monitor() {
    // A small always-on-top window (picture in picture) appears on D1 over the maximised app and is never
    // activated; the focus is on D2. D1's front stays the app that was last active there.
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\app.exe", "app", D1);
    seen(&mut m, 2, "c:\\other.exe", "other", D2);
    m.apply(Event::Activated(1), 0);
    m.apply(Event::Activated(2), 0);
    seen(&mut m, 3, "c:\\pip.exe", "pip", D1);
    assert_eq!(m.front_on(D1).unwrap().hwnd, 1);
}

#[test]
fn a_window_moved_to_another_monitor_changes_both_fronts() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "a", D1);
    seen(&mut m, 2, "c:\\b.exe", "b", D1);
    m.apply(Event::Activated(2), 0);
    m.apply(Event::Activated(1), 0);
    assert_eq!(m.front_on(D1).unwrap().app, id("c:\\a.exe"));
    let d = m.apply(
        Event::Monitor {
            hwnd: 1,
            monitor: D2.into(),
        },
        0,
    );
    assert!(d.front);
    assert_eq!(m.front_on(D2).unwrap().app, id("c:\\a.exe"));
    assert_eq!(m.front_on(D1).unwrap().app, id("c:\\b.exe"));
}

#[test]
fn a_minimised_window_is_not_the_front_and_keeps_its_monitor() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "a", D2);
    seen(&mut m, 2, "c:\\b.exe", "b", D2);
    m.apply(Event::Activated(2), 0);
    m.apply(Event::Activated(1), 0);
    assert_eq!(m.front_on(D2).unwrap().hwnd, 1);
    m.apply(
        Event::Minimized {
            hwnd: 1,
            minimized: true,
        },
        0,
    );
    assert_eq!(m.front_on(D2).unwrap().hwnd, 2);
    // A re-read of a minimised window cannot tell the monitor: it stays.
    m.apply(
        Event::Seen {
            hwnd: 1,
            facts: Some(Facts {
                monitor: None,
                minimized: true,
                ..facts("c:\\a.exe", "a", D1)
            }),
        },
        0,
    );
    assert_eq!(m.app(&id("c:\\a.exe")).unwrap().windows[0].monitor, D2);
    m.apply(
        Event::Minimized {
            hwnd: 2,
            minimized: true,
        },
        0,
    );
    assert_eq!(m.front_on(D2), None);
    m.apply(
        Event::Minimized {
            hwnd: 1,
            minimized: false,
        },
        0,
    );
    assert_eq!(m.front_on(D2).unwrap().hwnd, 1);
}

#[test]
fn a_window_that_stops_counting_leaves_and_returns() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "a", D1);
    m.apply(Event::Activated(1), 0);
    // Cloaked: another virtual desktop.
    let d = m.apply(
        Event::Seen {
            hwnd: 1,
            facts: None,
        },
        0,
    );
    assert!(d.dock && d.front);
    assert!(m.apps().is_empty());
    assert_eq!(m.foreground(), None);
    assert!(seen(&mut m, 1, "c:\\a.exe", "a", D1).dock);
    assert_eq!(m.apps().len(), 1);
}

#[test]
fn a_window_whose_identity_changes_moves_to_the_other_app() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\host.exe", "x", D1);
    seen(&mut m, 2, "c:\\host.exe", "y", D1);
    seen(&mut m, 1, "c:\\real.exe", "x", D1);
    assert_eq!(ids(&m), vec![id("c:\\host.exe"), id("c:\\real.exe")]);
    seen(&mut m, 2, "c:\\real.exe", "y", D1);
    assert_eq!(ids(&m), vec![id("c:\\real.exe")]);
    assert_eq!(m.app(&id("c:\\real.exe")).unwrap().windows.len(), 2);
}

#[test]
fn a_launch_bounces_until_the_first_window_of_that_identity() {
    let mut m = Model::new();
    let d = m.apply(Event::Launch(id("c:\\a.exe")), 1_000);
    assert!(d.dock);
    let apps = m.apps();
    assert_eq!(apps.len(), 1);
    assert!(apps[0].starting && !apps[0].is_running());
    assert_eq!(m.next_deadline(), Some(1_000 + STARTING_MS));
    // A window of another app does not end it.
    seen(&mut m, 5, "c:\\other.exe", "", D1);
    assert!(m.app(&id("c:\\a.exe")).unwrap().starting);
    let d = seen(&mut m, 6, "c:\\a.exe", "a", D1);
    assert!(d.dock);
    let a = m.app(&id("c:\\a.exe")).unwrap();
    assert!(!a.starting && a.is_running());
    assert_eq!(m.next_deadline(), None);
}

#[test]
fn starting_ends_after_ten_seconds_and_the_empty_app_goes() {
    let mut m = Model::new();
    m.apply(Event::Launch(id("c:\\a.exe")), 100);
    assert!(!m.expire(100 + STARTING_MS - 1).any());
    assert_eq!(m.apps().len(), 1);
    let d = m.expire(100 + STARTING_MS);
    assert!(d.dock);
    assert!(m.apps().is_empty());
    assert_eq!(m.next_deadline(), None);
}

#[test]
fn stopping_a_launch_ends_the_bounce_under_any_of_its_identities() {
    let mut m = Model::new();
    m.apply(Event::Launch(id("c:\\a.exe")), 0);
    assert!(!m.stop_starting(&[id("c:\\b.exe")]).any());
    assert!(m.apps()[0].starting);
    assert!(m.stop_starting(&[id("c:\\b.exe"), id("c:\\a.exe")]).dock);
    assert!(m.apps().is_empty());
    assert_eq!(m.next_deadline(), None);
}

#[test]
fn a_launch_of_a_running_app_does_not_bounce_and_a_second_launch_restarts_the_timer() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "", D1);
    assert!(!m.apply(Event::Launch(id("c:\\a.exe")), 0).any());
    assert_eq!(m.next_deadline(), None);
    m.apply(Event::Launch(id("c:\\b.exe")), 0);
    m.apply(Event::Launch(id("c:\\b.exe")), 4_000);
    assert_eq!(m.next_deadline(), Some(4_000 + STARTING_MS));
    // Two starting apps: the nearer deadline first.
    m.apply(Event::Launch(id("c:\\c.exe")), 1_000);
    assert_eq!(m.next_deadline(), Some(1_000 + STARTING_MS));
    assert_eq!(
        ids(&m),
        vec![id("c:\\a.exe"), id("c:\\b.exe"), id("c:\\c.exe")]
    );
}

#[test]
fn a_starting_app_keeps_its_place_when_its_window_arrives() {
    let mut m = Model::new();
    m.apply(Event::Launch(id("c:\\a.exe")), 0);
    seen(&mut m, 1, "c:\\b.exe", "", D1);
    seen(&mut m, 2, "c:\\a.exe", "", D1);
    assert_eq!(ids(&m), vec![id("c:\\a.exe"), id("c:\\b.exe")]);
}

#[test]
fn a_scan_replaces_the_set_and_keeps_what_is_known() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "a", D1);
    seen(&mut m, 2, "c:\\b.exe", "b", D1);
    m.apply(Event::Activated(2), 0);
    let scan = vec![
        (3, facts("c:\\c.exe", "c", D1)),
        (2, facts("c:\\b.exe", "b2", D1)),
    ];
    let d = m.apply(Event::Scan(scan), 0);
    assert!(d.dock);
    assert_eq!(ids(&m), vec![id("c:\\b.exe"), id("c:\\c.exe")]);
    assert_eq!(m.foreground(), Some(2));
    assert_eq!(m.app(&id("c:\\b.exe")).unwrap().windows[0].title, "b2");
    assert!(!m.contains(1));
}

#[test]
fn a_scan_lists_topmost_first_so_the_topmost_window_is_the_most_recent() {
    let mut m = Model::new();
    let scan = vec![
        (1, facts("c:\\a.exe", "top", D1)),
        (2, facts("c:\\a.exe", "below", D1)),
    ];
    m.apply(Event::Scan(scan), 0);
    assert_eq!(m.front_on(D1).unwrap().title, "top");
    assert_eq!(
        m.apps()[0]
            .windows
            .iter()
            .map(|w| w.hwnd)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
}

#[test]
fn repeated_identical_events_change_nothing() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "a", D1);
    m.apply(Event::Activated(1), 0);
    assert!(!seen(&mut m, 1, "c:\\a.exe", "a", D1).any());
    assert!(!m
        .apply(
            Event::Seen {
                hwnd: 5,
                facts: None
            },
            0
        )
        .any());
    assert!(!m.apply(Event::Destroyed(5), 0).any());
    assert!(!m
        .apply(
            Event::Monitor {
                hwnd: 1,
                monitor: D1.into()
            },
            0
        )
        .any());
}
