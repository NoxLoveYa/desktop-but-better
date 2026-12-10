//! The trailing group: stacks and the Recycle Bin at the end of the dock (`docs/dock-extras.md` 2.1).

use super::*;
use dbb_config::KnownFolder;

fn downloads() -> Stack {
    Stack::of_known(KnownFolder::Downloads)
}

fn folder(path: &str, name: Option<&str>) -> Stack {
    Stack {
        known: None,
        path: Some(path.into()),
        sort: dbb_config::StackSort::default(),
        name: name.map(Into::into),
    }
}

/// Pins `a` and `b`, one running app that is not pinned (`c`).
fn apps_part(pinned: bool, running: bool, show_running: bool) -> Vec<Slot> {
    let pins = [
        pin(None, Some(r"C:\a.exe"), None),
        pin(None, Some(r"C:\b.exe"), None),
    ];
    let pins: &[Pin] = if pinned { &pins } else { &[] };
    let apps = [app(path_id(r"c:\c.exe"), 1, false, false)];
    let apps: &[AppInfo] = if running { &apps } else { &[] };
    build(pins, apps, show_running)
}

fn keys_of(s: &[Slot]) -> Vec<&str> {
    s.iter()
        .map(|s| s.item().map_or("|", |i| i.key.as_str()))
        .collect()
}

#[test]
fn the_order_is_start_pins_running_then_the_stacks_and_the_bin() {
    let stacks = [downloads(), folder(r"D:\Work", None)];
    let s = with_trailing(with_start(apps_part(true, true, true), true), &stacks, true);
    assert_eq!(
        keys_of(&s),
        [
            START_KEY,
            "path:c:\\a.exe",
            "path:c:\\b.exe",
            "|",
            "path:c:\\c.exe",
            "|",
            "dbb:stack:0",
            "dbb:stack:1",
            BIN_KEY
        ]
    );
    assert_eq!(kinds(&s).iter().filter(|k| **k == Kind::Divider).count(), 2);
}

#[test]
fn every_combination_has_one_divider_before_the_group_and_none_at_the_edges_or_in_a_row() {
    for bits in 0u32..128 {
        let on = |b: u32| bits & (1 << b) != 0;
        let stacks: Vec<Stack> = if on(4) {
            vec![downloads(), folder(r"D:\Work", None)]
        } else {
            Vec::new()
        };
        let before = with_start(apps_part(on(1), on(2), on(3)), on(0));
        let s = with_trailing(before.clone(), &stacks, on(5));
        let group = stacks.len() + usize::from(on(5));
        assert_eq!(
            s.len(),
            before.len() + group + usize::from(group > 0 && !before.is_empty())
        );
        assert_eq!(
            &s[..before.len()],
            &before[..],
            "the part before is untouched"
        );
        let k = kinds(&s);
        assert_ne!(k.first(), Some(&Kind::Divider), "bits {bits:b}");
        assert_ne!(k.last(), Some(&Kind::Divider), "bits {bits:b}");
        assert!(
            k.windows(2).all(|w| w != [Kind::Divider, Kind::Divider]),
            "bits {bits:b}"
        );
        // Whatever is shown before the group, a divider stands between it and the group.
        if group > 0 && !before.is_empty() {
            assert_eq!(s[before.len()], Slot::Divider, "bits {bits:b}");
        }
    }
}

#[test]
fn an_empty_group_adds_nothing_and_nothing_before_adds_no_divider() {
    let before = with_start(apps_part(true, true, true), true);
    assert_eq!(with_trailing(before.clone(), &[], false), before);
    assert!(with_trailing(Vec::new(), &[], false).is_empty());
    let alone = with_trailing(Vec::new(), &[downloads()], true);
    assert_eq!(keys_of(&alone), ["dbb:stack:0", BIN_KEY]);
    assert_eq!(kinds(&alone), [Kind::Icon, Kind::Icon]);
    let bin = with_trailing(Vec::new(), &[], true);
    assert_eq!(keys_of(&bin), [BIN_KEY]);
}

#[test]
fn the_start_button_alone_gets_a_divider_before_the_group() {
    let s = with_trailing(with_start(Vec::new(), true), &[downloads()], false);
    assert_eq!(keys_of(&s), [START_KEY, "|", "dbb:stack:0"]);
}

#[test]
fn keys_are_the_documented_forms_and_stay_apart_from_apps() {
    assert_eq!(stack_key(3), "dbb:stack:3");
    assert_eq!(BIN_KEY, "dbb:bin");
    let stacks = [downloads(), downloads()];
    let s = with_trailing(apps_part(true, true, true), &stacks, true);
    let mut seen = std::collections::HashSet::new();
    for i in s.iter().filter_map(Slot::item) {
        assert!(seen.insert(i.key.clone()), "{} repeats", i.key);
        assert_eq!(i.hash(), key_hash(&i.key));
    }
    // The key follows the index into `dock.stacks`, so it is the same with or without the pins before it.
    let bare = with_trailing(Vec::new(), &stacks, true);
    assert_eq!(
        bare[1].item().unwrap().hash(),
        s[s.len() - 2].item().unwrap().hash()
    );
}

#[test]
fn specials_are_never_pinned_never_running_and_have_no_app() {
    let s = with_trailing(Vec::new(), &[downloads(), folder(r"D:\Work", None)], true);
    for i in s.iter().filter_map(Slot::item) {
        assert!(!i.pinned && !i.running() && !i.foreground() && !i.attention() && !i.starting());
        assert!(!i.is_start() && i.app.is_none());
    }
    assert_eq!(
        s.iter()
            .filter_map(Slot::item)
            .map(|i| i.special)
            .collect::<Vec<_>>(),
        [Special::Stack(0), Special::Stack(1), Special::Bin]
    );
}

#[test]
fn a_stack_is_labelled_by_its_name_or_its_folder_and_has_a_target_only_for_a_path() {
    let stacks = [
        downloads(),
        folder(r"D:\Work\Projects\", None),
        folder(r"E:\x", Some("  Mine ")),
        Stack::of_known(KnownFolder::Home),
    ];
    let s = with_trailing(Vec::new(), &stacks, true);
    let item = |i: usize| s[i].item().unwrap();
    assert_eq!(item(0).name, "Downloads");
    assert_eq!(item(1).name, "Projects");
    assert_eq!(item(2).name, "Mine");
    assert_eq!(item(3).name, "Home");
    assert_eq!(item(4).name, BIN_NAME);
    assert!(
        item(0).target.is_none(),
        "a known folder is resolved when its icon is asked for"
    );
    assert_eq!(
        item(1).target,
        Some(Target::from_path(r"D:\Work\Projects\"))
    );
}

#[test]
fn the_trailing_group_leaves_the_pins_and_the_reorder_alone() {
    let pins = vec![
        pin(None, Some(r"C:\a.exe"), None),
        pin(None, Some(r"C:\b.exe"), None),
        pin(None, Some(r"C:\c.exe"), None),
    ];
    let plain = with_start(build(&pins, &[], true), true);
    let with = with_trailing(plain.clone(), &[downloads()], true);
    assert_eq!(lead(&with), lead(&plain));
    assert_eq!(
        lead(&with_trailing(
            build(&pins, &[], true),
            &[downloads()],
            true
        )),
        0
    );
    // The pinned items, the way the dock counts them (after Start, up to the first non-pinned slot), are the pins.
    let pinned: Vec<String> = with
        .iter()
        .skip(lead(&with))
        .map_while(|s| s.item().filter(|i| i.pinned))
        .map(|i| i.key.clone())
        .collect();
    assert_eq!(pinned, keys(&pins));
    assert_eq!(pin_slots(&pins).len(), 3, "the specials are no pins");
    let mut moved = pins.clone();
    assert!(reorder_pins(&mut moved, &pinned, 0, 2));
    assert_eq!(paths(&moved), [r"C:\b.exe", r"C:\c.exe", r"C:\a.exe"]);
}

#[test]
fn clicks_on_specials_route_by_button() {
    let s = with_trailing(
        with_start(Vec::new(), true),
        &[downloads(), downloads()],
        true,
    );
    let act = |i: usize, right: bool| s[i].item().unwrap().special_action(right);
    assert_eq!(
        (act(0, false), act(0, true)),
        (
            Some(SpecialAction::OpenStart),
            Some(SpecialAction::PowerMenu)
        )
    );
    assert_eq!(
        (act(2, false), act(2, true)),
        (
            Some(SpecialAction::OpenStack(0)),
            Some(SpecialAction::StackMenu(0))
        )
    );
    assert_eq!(
        (act(3, false), act(3, true)),
        (
            Some(SpecialAction::OpenStack(1)),
            Some(SpecialAction::StackMenu(1))
        )
    );
    assert_eq!(
        (act(4, false), act(4, true)),
        (Some(SpecialAction::OpenBin), Some(SpecialAction::BinMenu))
    );
    // An app keeps its own click and menu.
    let app = build(&[pin(None, Some(r"C:\a.exe"), None)], &[], true);
    let app = app[0].item().unwrap();
    assert_eq!(
        (app.special_action(false), app.special_action(true)),
        (None, None)
    );
    // Start's own routing is the same as before.
    assert_eq!(
        s[0].item().unwrap().start_action(true),
        Some(StartAction::PowerMenu)
    );
    assert_eq!(s[2].item().unwrap().start_action(false), None);
}
