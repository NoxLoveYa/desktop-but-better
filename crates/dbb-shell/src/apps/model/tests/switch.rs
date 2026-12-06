use super::*;

fn opened_of(m: &Model, app: &str) -> Vec<(Hwnd, u64)> {
    let mut v: Vec<(Hwnd, u64)> = m
        .app(&id(app))
        .unwrap()
        .windows
        .iter()
        .map(|w| (w.hwnd, w.opened))
        .collect();
    v.sort_by_key(|(_, o)| *o);
    v
}

#[test]
fn opened_numbers_follow_the_first_sight_not_the_activation() {
    let mut m = Model::new();
    seen(&mut m, 10, "c:\\a.exe", "a1", D1);
    seen(&mut m, 11, "c:\\a.exe", "a2", D1);
    seen(&mut m, 12, "c:\\a.exe", "a3", D1);
    // The most recent activation comes first in the list, but `opened` stays in the order of the first sight.
    m.apply(Event::Activated(12), 0);
    m.apply(Event::Activated(10), 0);
    let windows = m.app(&id("c:\\a.exe")).unwrap().windows;
    assert_eq!(
        windows.iter().map(|w| w.hwnd).collect::<Vec<_>>(),
        [10, 12, 11]
    );
    assert_eq!(
        opened_of(&m, "c:\\a.exe")
            .iter()
            .map(|(h, _)| *h)
            .collect::<Vec<_>>(),
        [10, 11, 12]
    );
}

#[test]
fn opened_is_stable_across_seen_updates_and_unique() {
    let mut m = Model::new();
    seen(&mut m, 10, "c:\\a.exe", "a1", D1);
    seen(&mut m, 11, "c:\\a.exe", "a2", D1);
    let before = opened_of(&m, "c:\\a.exe");
    // Seen again with a new title and as minimised: same number.
    m.apply(
        Event::Seen {
            hwnd: 10,
            facts: Some(Facts {
                minimized: true,
                ..facts("c:\\a.exe", "renamed", D1)
            }),
        },
        0,
    );
    m.apply(
        Event::Scan(vec![
            (10, facts("c:\\a.exe", "x", D1)),
            (11, facts("c:\\a.exe", "y", D1)),
        ]),
        0,
    );
    assert_eq!(opened_of(&m, "c:\\a.exe"), before);
    assert_ne!(before[0].1, before[1].1);
}

#[test]
fn a_window_that_goes_and_comes_back_is_a_new_window() {
    let mut m = Model::new();
    seen(&mut m, 10, "c:\\a.exe", "a", D1);
    seen(&mut m, 11, "c:\\a.exe", "b", D1);
    m.apply(Event::Destroyed(10), 0);
    seen(&mut m, 10, "c:\\a.exe", "a again", D1);
    let order: Vec<Hwnd> = opened_of(&m, "c:\\a.exe").iter().map(|(h, _)| *h).collect();
    assert_eq!(order, [11, 10]);
}

#[test]
fn the_switch_list_is_every_window_most_recent_first_with_minimised_ones_in_place() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "a1", D1);
    seen(&mut m, 2, "c:\\b.exe", "b1", D2);
    seen(&mut m, 3, "c:\\a.exe", "a2", D1);
    for h in [1, 2, 3, 2] {
        m.apply(Event::Activated(h), 0);
    }
    m.apply(
        Event::Minimized {
            hwnd: 3,
            minimized: true,
        },
        0,
    );
    let list = m.switch_list();
    assert_eq!(list.iter().map(|e| e.hwnd).collect::<Vec<_>>(), [2, 3, 1]);
    assert_eq!(list[0].app, id("c:\\b.exe"));
    assert_eq!(list[0].title, "b1");
    assert_eq!(list[0].monitor, D2);
    assert!(!list[0].minimized);
    assert_eq!(list[1].app, id("c:\\a.exe"));
    assert!(list[1].minimized, "a minimised window keeps its place");
    assert!(Model::new().switch_list().is_empty());
}

#[test]
fn the_switch_list_is_not_filtered_by_monitor() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "a1", D1);
    seen(&mut m, 2, "c:\\b.exe", "b1", D2);
    seen(&mut m, 3, "c:\\c.exe", "c1", "\\\\.\\DISPLAY3");
    for h in [1, 2, 3] {
        m.apply(Event::Activated(h), 0);
    }
    let list = m.switch_list();
    assert_eq!(list.iter().map(|e| e.hwnd).collect::<Vec<_>>(), [3, 2, 1]);
    let monitors: std::collections::HashSet<_> = list.iter().map(|e| e.monitor.clone()).collect();
    assert_eq!(monitors.len(), 3, "windows of three monitors, all listed");
}

/// The window an Alt+Tab opened with `front` in front selects first (before any further Tab).
fn first_pick(m: &Model, front: Hwnd) -> Hwnd {
    let list: Vec<Hwnd> = m.switch_list().iter().map(|e| e.hwnd).collect();
    list[crate::switcher::session::initial_selection(&list, front, false)]
}

/// Three windows, A (1) in front, then B (2), then C (3).
fn three_windows() -> Model {
    let mut m = Model::new();
    for (h, title) in [(1, "a"), (2, "b"), (3, "c")] {
        seen(&mut m, h, "c:\\a.exe", title, D1);
    }
    for h in [3, 2, 1] {
        m.apply(Event::Activated(h), 0);
    }
    m
}

#[test]
fn a_front_window_the_model_has_not_heard_of_yet_lags_behind() {
    let m = three_windows();
    assert!(!m.lags_behind(1), "already the foreground");
    assert!(m.lags_behind(3), "tracked, event not taken");
    assert!(!m.lags_behind(0), "no foreground");
    assert!(!m.lags_behind(99), "not a window we track (ours, say)");
}

#[test]
fn quick_taps_whose_events_are_late_pick_the_wrong_window_unless_the_model_catches_up() {
    // Tap 1: A to C (two Tabs). Tap 2: back to A. Tap 3 must go to C again (Windows: the most recent other window).
    // The foreground events of taps 1 and 2 have not been taken when the next Alt+Tab comes.
    let late = three_windows();
    assert_eq!(first_pick(&late, 1), 2, "tap 1 opens on B, Tab moves to C");
    assert_eq!(first_pick(&late, 3), 1, "tap 2 (C in front): back to A");
    assert_eq!(
        first_pick(&late, 1),
        2,
        "tap 3 (A in front) with the old order: B, not C"
    );

    let mut synced = three_windows();
    for (front, expect) in [(3, 1), (1, 3)] {
        if synced.lags_behind(front) {
            synced.apply(Event::Activated(front), 0);
        }
        assert_eq!(first_pick(&synced, front), expect, "front {front}");
    }
    // The late events change nothing when they arrive.
    let order = synced.switch_list();
    synced.apply(Event::Activated(3), 0);
    synced.apply(Event::Activated(1), 0);
    assert_eq!(synced.switch_list(), order);
}

#[test]
fn a_foreground_that_is_not_a_tracked_window_leaves_the_order_alone() {
    // The overlay's own window takes the foreground during a session.
    let mut m = three_windows();
    let before = m.switch_list();
    m.apply(Event::Activated(777), 0);
    assert_eq!(m.switch_list(), before);
    assert_eq!(m.foreground(), None);
}

#[test]
fn the_switch_list_drops_destroyed_windows() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "a", D1);
    seen(&mut m, 2, "c:\\a.exe", "b", D1);
    m.apply(Event::Destroyed(1), 0);
    assert_eq!(
        m.switch_list().iter().map(|e| e.hwnd).collect::<Vec<_>>(),
        [2]
    );
}
