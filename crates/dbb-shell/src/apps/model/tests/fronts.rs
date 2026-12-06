use super::*;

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
fn one_app_is_the_same_as_its_entry_of_the_list_and_an_unknown_one_is_none() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "a1", D1);
    seen(&mut m, 2, "c:\\b.exe", "b", D2);
    seen(&mut m, 3, "c:\\a.exe", "a2", D2);
    m.apply(Event::Activated(3), 0);
    m.apply(
        Event::Minimized {
            hwnd: 1,
            minimized: true,
        },
        0,
    );
    for app in m.apps() {
        assert_eq!(m.app(&app.id), Some(app));
    }
    assert_eq!(m.app(&id("c:\\none.exe")), None);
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
