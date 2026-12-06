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
