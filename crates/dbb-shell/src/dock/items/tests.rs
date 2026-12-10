mod trailing;

use super::*;
use crate::apps::WindowInfo;

fn pin(aumid: Option<&str>, path: Option<&str>, name: Option<&str>) -> Pin {
    Pin {
        aumid: aumid.map(Into::into),
        path: path.map(Into::into),
        args: None,
        name: name.map(Into::into),
    }
}

fn app(id: AppId, windows: usize, fg: bool, starting: bool) -> AppInfo {
    let w = |h| WindowInfo {
        hwnd: h,
        title: String::new(),
        monitor: String::new(),
        minimized: false,
        attention: false,
        foreground: fg,
        opened: h as u64,
    };
    AppInfo {
        id,
        windows: (0..windows as isize).map(w).collect(),
        foreground: fg,
        attention: false,
        starting,
    }
}

fn path_id(p: &str) -> AppId {
    AppId::from_path(p).unwrap()
}

fn kinds(s: &[Slot]) -> Vec<Kind> {
    s.iter().map(Slot::kind).collect()
}

#[test]
fn pinned_first_then_a_divider_then_the_other_running_apps() {
    let pins = [
        pin(None, Some(r"C:\a\one.exe"), None),
        pin(None, Some(r"C:\a\two.exe"), Some("Two!")),
    ];
    let apps = [
        app(path_id(r"c:\a\two.exe"), 1, false, false),
        app(path_id(r"c:\b\three.exe"), 2, true, false),
    ];
    let s = build(&pins, &apps, true);
    assert_eq!(
        kinds(&s),
        vec![Kind::Icon, Kind::Icon, Kind::Divider, Kind::Icon]
    );
    let item = |i: usize| s[i].item().unwrap();
    assert!(item(0).pinned && !item(0).running(), "pinned, not running");
    assert!(item(1).pinned && item(1).running());
    assert_eq!(item(1).name, "Two!");
    assert!(!item(3).pinned && item(3).foreground());
    assert_eq!(item(3).name, "Three");
}

#[test]
fn a_pin_matches_the_running_app_by_aumid_or_by_path() {
    let pins = [pin(Some("Vendor.App!Main"), Some(r"C:\x\app.exe"), None)];
    for id in [
        AppId::from_aumid("vendor.app!main").unwrap(),
        path_id(r"C:\X\App.exe"),
    ] {
        let s = build(&pins, &[app(id, 1, false, false)], true);
        assert_eq!(s.len(), 1, "matched, so no second icon");
        assert!(s[0].item().unwrap().running());
    }
}

#[test]
fn file_explorer_is_one_item_whichever_way_it_is_pinned() {
    let running = app(AppId::explorer(), 1, true, false);
    let other = app(path_id(r"c:\b\other.exe"), 1, false, false);
    // The pin the import writes (AUMID only), a pin by the image path, and one with both.
    let pins = [
        pin(
            Some("Microsoft.Windows.Explorer"),
            None,
            Some("File Explorer"),
        ),
        pin(None, Some(r"C:\Windows\explorer.exe"), None),
        pin(
            Some("Microsoft.Windows.Explorer"),
            Some(r"C:\Windows\explorer.exe"),
            None,
        ),
    ];
    for p in pins {
        let s = build(&[p], &[running.clone(), other.clone()], true);
        assert_eq!(
            kinds(&s),
            vec![Kind::Icon, Kind::Divider, Kind::Icon],
            "pinned Explorer, divider, the other app"
        );
        let explorer = s[0].item().unwrap();
        assert!(explorer.pinned && explorer.running() && explorer.foreground());
        assert!(
            !s[2].item().unwrap().pinned,
            "only the other app is listed after the divider"
        );
    }
    // A window of explorer.exe that is not a folder window keeps its own item (it matches only a path pin).
    let desktop_like = app(path_id(r"c:\windows\explorer.exe"), 1, false, false);
    let s = build(
        &[pin(Some("Microsoft.Windows.Explorer"), None, None)],
        std::slice::from_ref(&desktop_like),
        true,
    );
    assert_eq!(kinds(&s), vec![Kind::Icon, Kind::Divider, Kind::Icon]);
    let s = build(
        &[pin(None, Some(r"C:\Windows\explorer.exe"), None)],
        &[desktop_like],
        true,
    );
    assert_eq!(kinds(&s), vec![Kind::Icon]);
    assert!(s[0].item().unwrap().running());
}

#[test]
fn an_empty_aumid_in_a_pin_matches_nothing() {
    // The rule that an empty AUMID is no identity: the pin falls back to its path, and a running app with an empty
    // AUMID is never matched by it.
    let pins = [pin(Some(""), Some(r"C:\a.exe"), None)];
    assert_eq!(pin_ids(&pins[0]), vec![path_id(r"c:\a.exe")]);
    assert!(pin_ids(&pin(Some(" "), None, None)).is_empty());
    let s = build(&pins, &[app(path_id(r"c:\a.exe"), 1, false, false)], true);
    assert!(s.len() == 1 && s[0].item().unwrap().running());
}

#[test]
fn no_divider_when_one_side_is_empty() {
    let pins = [pin(None, Some(r"C:\a.exe"), None)];
    assert_eq!(kinds(&build(&pins, &[], true)), vec![Kind::Icon]);
    let apps = [app(path_id(r"c:\b.exe"), 1, false, false)];
    assert_eq!(kinds(&build(&[], &apps, true)), vec![Kind::Icon]);
    assert!(build(&[], &[], true).is_empty());
}

#[test]
fn running_apps_can_be_left_out() {
    let pins = [pin(None, Some(r"C:\a.exe"), None)];
    let apps = [
        app(path_id(r"c:\a.exe"), 1, true, false),
        app(path_id(r"c:\b.exe"), 1, false, false),
    ];
    let s = build(&pins, &apps, false);
    assert_eq!(kinds(&s), vec![Kind::Icon]);
    assert!(
        s[0].item().unwrap().foreground(),
        "a pinned app still shows its state"
    );
}

#[test]
fn a_starting_app_without_a_window_gets_an_icon_and_a_dead_pin_is_dropped() {
    let apps = [app(path_id(r"c:\b.exe"), 0, false, true)];
    let s = build(&[], &apps, true);
    assert_eq!(s.len(), 1);
    assert!(s[0].item().unwrap().starting() && !s[0].item().unwrap().running());
    assert!(
        build(&[Pin::default()], &[], true).is_empty(),
        "a pin with nothing to start is not shown"
    );
}

#[test]
fn the_same_app_pinned_twice_shows_once() {
    let p = pin(None, Some(r"C:\a.exe"), None);
    assert_eq!(build(&[p.clone(), p], &[], true).len(), 1);
}

#[test]
fn the_start_item_is_first_never_pinned_never_running_and_not_in_the_pins() {
    let pins = [pin(None, Some(r"C:\a\one.exe"), None)];
    let apps = [
        app(path_id(r"c:\a\one.exe"), 1, true, false),
        app(path_id(r"c:\b\two.exe"), 1, false, false),
    ];
    let without = with_start(build(&pins, &apps, true), false);
    assert_eq!(
        without,
        build(&pins, &apps, true),
        "off: the items are what `build` gives"
    );
    assert!(without.iter().filter_map(Slot::item).all(|i| !i.is_start()));
    let with = with_start(build(&pins, &apps, true), true);
    assert_eq!(
        kinds(&with),
        vec![Kind::Icon, Kind::Icon, Kind::Divider, Kind::Icon],
        "one icon wider, no divider after Start"
    );
    let start = with[0].item().unwrap();
    assert!(
        start.is_start()
            && !start.pinned
            && !start.running()
            && !start.foreground()
            && !start.attention()
            && !start.starting()
    );
    assert_eq!(
        (start.key.as_str(), start.name.as_str()),
        (START_KEY, "Start")
    );
    assert!(
        start.target.is_none() && start.app.is_none(),
        "no app to launch or match"
    );
    assert_eq!(lead(&with), 1);
    assert_eq!(lead(&without), 0);
    // The pinned items follow it unchanged, and the pins the dock saves are the ones without it.
    let pinned: Vec<&Item> = with
        .iter()
        .filter_map(Slot::item)
        .filter(|i| i.pinned)
        .collect();
    assert_eq!(pinned.len(), 1);
    assert_eq!(pin_slots(&pins).len(), 1, "Start is no pin");
    assert!(with
        .iter()
        .filter_map(Slot::item)
        .skip(1)
        .all(|i| !i.is_start()));
    // With nothing else to show, the Start item is the whole dock.
    assert_eq!(with_start(build(&[], &[], true), true).len(), 1);
}

#[test]
fn a_click_on_the_start_item_opens_start_and_a_right_click_the_power_menu() {
    let start = Item::start();
    assert_eq!(start.start_action(false), Some(StartAction::OpenStart));
    assert_eq!(start.start_action(true), Some(StartAction::PowerMenu));
    // Any other item keeps its own click (launch / activate) and its icon menu.
    let s = build(&[pin(None, Some(r"C:\a.exe"), None)], &[], true);
    let other = s[0].item().unwrap();
    assert_eq!(
        (other.start_action(false), other.start_action(true)),
        (None, None)
    );
}

fn keys(pins: &[Pin]) -> Vec<String> {
    pin_slots(pins).into_iter().map(|(_, k)| k).collect()
}

fn paths(pins: &[Pin]) -> Vec<&str> {
    pins.iter()
        .map(|p| p.path.as_deref().unwrap_or("-"))
        .collect()
}

#[test]
fn pin_slots_match_what_build_shows_and_skip_dead_pins_and_repeats() {
    let pins = [
        pin(None, Some(r"C:\a.exe"), None),
        Pin::default(),
        pin(None, Some(r"C:\b.exe"), None),
        pin(None, Some(r"c:\A.EXE"), None),
        pin(None, Some(r"C:\c.exe"), None),
    ];
    let slots = pin_slots(&pins);
    assert_eq!(
        slots.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
        vec![0, 2, 4]
    );
    let built: Vec<String> = build(&pins, &[], true)
        .iter()
        .filter_map(Slot::item)
        .map(|i| i.key.clone())
        .collect();
    assert_eq!(
        built,
        keys(&pins),
        "the same keys in the same order as the dock's items"
    );
}

#[test]
fn a_pinned_item_moves_to_another_position() {
    let mut pins = vec![
        pin(None, Some(r"C:\a.exe"), None),
        pin(None, Some(r"C:\b.exe"), None),
        pin(None, Some(r"C:\c.exe"), None),
        pin(None, Some(r"C:\d.exe"), None),
    ];
    let k = keys(&pins);
    assert!(reorder_pins(&mut pins, &k, 0, 2));
    assert_eq!(
        paths(&pins),
        [r"C:\b.exe", r"C:\c.exe", r"C:\a.exe", r"C:\d.exe"]
    );
    let k = keys(&pins);
    assert!(reorder_pins(&mut pins, &k, 3, 0));
    assert_eq!(
        paths(&pins),
        [r"C:\d.exe", r"C:\b.exe", r"C:\c.exe", r"C:\a.exe"]
    );
}

#[test]
fn reordering_keeps_pins_that_make_no_item_where_they_are() {
    let mut pins = vec![
        pin(None, Some(r"C:\a.exe"), None),
        Pin::default(),
        pin(None, Some(r"C:\b.exe"), None),
    ];
    let k = keys(&pins);
    assert!(reorder_pins(&mut pins, &k, 0, 1));
    assert_eq!(paths(&pins), [r"C:\b.exe", "-", r"C:\a.exe"]);
}

#[test]
fn a_stale_or_pointless_reorder_changes_nothing() {
    let mut pins = vec![
        pin(None, Some(r"C:\a.exe"), None),
        pin(None, Some(r"C:\b.exe"), None),
    ];
    let before = pins.clone();
    let k = keys(&pins);
    assert!(!reorder_pins(&mut pins, &k, 1, 1), "same place");
    assert!(!reorder_pins(&mut pins, &k, 0, 2), "past the end");
    assert!(!reorder_pins(&mut pins, &k, 5, 0));
    // The caller saw three pins, the file has two: the settings changed under the drag.
    let mut stale = k.clone();
    stale.push("path:c:\\c.exe".into());
    assert!(!reorder_pins(&mut pins, &stale, 0, 1));
    let mut other = k.clone();
    other.swap(0, 1);
    assert!(
        !reorder_pins(&mut pins, &other, 0, 1),
        "same pins in another order than the caller saw"
    );
    assert_eq!(pins, before);
}

#[test]
fn names_come_from_the_pin_then_the_path_then_the_aumid() {
    assert_eq!(name_of(Some("  Notes "), None, None), "Notes");
    assert_eq!(
        name_of(None, None, Some(r"C:\Tools\notepad++.exe")),
        "Notepad++"
    );
    assert_eq!(
        name_of(None, Some(&path_id(r"c:\tools\paint.exe")), None),
        "Paint"
    );
    let a = AppId::from_aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").unwrap();
    assert_eq!(name_of(None, Some(&a), None), "Windowscalculator");
    assert_eq!(name_of(None, Some(&AppId::Process(3)), None), "");
}

#[test]
fn keys_are_stable_and_distinct() {
    let apps = [
        app(path_id(r"c:\a.exe"), 1, false, false),
        app(path_id(r"c:\b.exe"), 1, false, false),
    ];
    let a = build(&[], &apps, true);
    let b = build(&[], &apps, true);
    assert_eq!(a[0].item().unwrap().hash(), b[0].item().unwrap().hash());
    assert_ne!(a[0].item().unwrap().hash(), a[1].item().unwrap().hash());
    // The same app keeps its key when it becomes pinned.
    let pinned = build(&[pin(None, Some(r"c:\a.exe"), None)], &apps, true);
    assert_eq!(pinned[0].item().unwrap().key, a[0].item().unwrap().key);
}
