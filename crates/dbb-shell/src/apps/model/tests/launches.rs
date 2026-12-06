use super::*;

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
