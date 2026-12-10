//! The dock extras' keys (`docs/dock-extras.md` 7.1): jump lists, stacks, the Recycle Bin and the hot corners. Defaults,
//! round trip, clamping, bad values and the change report.

use serde_json::json;

use super::*;
use crate::default_stacks;

fn at<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(v, |v, part| v.get(part))
}

/// Two stacks that differ in every field (for the all-keys round trip).
pub(super) fn sample_stacks() -> Vec<Stack> {
    vec![
        Stack::of_known(KnownFolder::Documents),
        Stack {
            known: None,
            path: Some(r"D:\Projects\Art".into()),
            sort: StackSort::Name,
            name: Some("Art".into()),
        },
    ]
}

/// Four different actions and a delay that is not the default.
pub(super) fn sample_corners() -> HotCorners {
    HotCorners {
        top_left: CornerAction::Launcher,
        top_right: CornerAction::TaskView,
        bottom_left: CornerAction::Lock,
        bottom_right: CornerAction::ShowDesktop,
        delay_ms: 650,
    }
}

/// The settings that a file with only `section.key: value` gives, and the warnings.
fn read(section: &str, key: &str, value: &str) -> Parsed {
    parse(&format!(r#"{{"{section}": {{"{key}": {value}}}}}"#)).unwrap()
}

#[test]
fn every_key_is_written_with_its_default() {
    let file = to_value(&Settings::default());
    for (key, want) in [
        ("dock.jump_lists", json!(true)),
        ("dock.jump_list_items", json!(8)),
        (
            "dock.stacks",
            json!([{"known": "downloads", "sort": "added"}]),
        ),
        ("dock.stack_items", json!(20)),
        ("dock.recycle_bin", json!(true)),
        ("hot_corners.top_left", json!("none")),
        ("hot_corners.top_right", json!("none")),
        ("hot_corners.bottom_left", json!("none")),
        ("hot_corners.bottom_right", json!("none")),
        ("hot_corners.delay_ms", json!(300)),
    ] {
        assert_eq!(at(&file, key), Some(&want), "{key}");
    }
}

#[test]
fn a_file_from_before_the_extras_gets_the_stack_and_the_bin_and_no_corner() {
    // Owner decision D1: the code default is the release default, so an upgraded install gets both.
    let p = parse(r#"{"dock": {"icon_px": 60}}"#).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let s = p.settings;
    assert!(s.dock.jump_lists && s.dock.recycle_bin);
    assert_eq!((s.dock.jump_list_items, s.dock.stack_items), (8, 20));
    assert_eq!(s.dock.stacks, [Stack::of_known(KnownFolder::Downloads)]);
    assert_eq!(s.hot_corners, HotCorners::default());
    assert_eq!(s.hot_corners.delay_ms, 300);
    assert_eq!(parse("{}").unwrap().settings, Settings::default());
}

#[test]
fn the_numbers_are_clamped_with_a_warning_and_rounded() {
    for (section, key, raw, want) in [
        ("dock", "jump_list_items", "99", 20),
        ("dock", "jump_list_items", "-1", 0),
        ("dock", "jump_list_items", "12.6", 13),
        ("dock", "stack_items", "1", 4),
        ("dock", "stack_items", "500", 60),
        ("hot_corners", "delay_ms", "9999", 1500),
        ("hot_corners", "delay_ms", "-50", 0),
    ] {
        let p = read(section, key, raw);
        let got = match key {
            "jump_list_items" => p.settings.dock.jump_list_items,
            "stack_items" => p.settings.dock.stack_items,
            _ => p.settings.hot_corners.delay_ms,
        };
        assert_eq!(got, want, "{section}.{key} = {raw}");
        // A whole number in these cases is outside the range; 12.6 is only rounded.
        let outside = raw.parse::<f64>().is_ok_and(|n| n.fract() == 0.0);
        assert_eq!(
            p.warnings.len(),
            usize::from(outside),
            "{section}.{key} = {raw}: {:?}",
            p.warnings
        );
        if outside {
            assert!(p.warnings[0].starts_with(&format!("{section}.{key}:")));
        }
    }
    // The limits themselves are the spec's.
    assert_eq!(
        (
            range::DOCK_JUMP_LIST_ITEMS.min,
            range::DOCK_JUMP_LIST_ITEMS.max
        ),
        (0.0, 20.0)
    );
    assert_eq!(
        (range::DOCK_STACK_ITEMS.min, range::DOCK_STACK_ITEMS.max),
        (4.0, 60.0)
    );
    assert_eq!(
        (
            range::HOT_CORNER_DELAY_MS.min,
            range::HOT_CORNER_DELAY_MS.max
        ),
        (0.0, 1500.0)
    );
}

#[test]
fn bad_values_fall_back_with_one_warning_each() {
    let p = parse(
        r#"{"dock": {"jump_lists": "yes", "jump_list_items": "many", "stack_items": [],
            "recycle_bin": 1},
            "hot_corners": {"top_left": "switcher", "top_right": 3, "bottom_left": "Lock",
            "bottom_right": null, "delay_ms": "fast"}}"#,
    )
    .unwrap();
    let defaults = Settings::default();
    assert_eq!(p.settings, defaults);
    assert_eq!(p.warnings.len(), 9, "{:?}", p.warnings);
    for key in [
        "dock.jump_lists",
        "dock.jump_list_items",
        "dock.stack_items",
        "dock.recycle_bin",
        "hot_corners.top_left",
        "hot_corners.top_right",
        "hot_corners.bottom_left",
        "hot_corners.bottom_right",
        "hot_corners.delay_ms",
    ] {
        assert!(
            p.warnings.iter().any(|w| w.starts_with(&format!("{key}:"))),
            "{key}: {:?}",
            p.warnings
        );
    }
    // The switcher is not a corner action (owner decision D8).
    assert!(!CornerAction::NAMES.contains(&"switcher"));
}

#[test]
fn every_corner_action_name_is_read_and_written() {
    for action in CornerAction::NAMES {
        let p = read("hot_corners", "top_left", &format!("\"{action}\""));
        assert!(p.warnings.is_empty(), "{action}: {:?}", p.warnings);
        assert_eq!(p.settings.hot_corners.top_left.name(), *action);
    }
    assert_eq!(
        CornerAction::NAMES,
        [
            "none",
            "launcher",
            "task_view",
            "show_desktop",
            "lock",
            "screensaver",
            "action_center"
        ]
    );
}

#[test]
fn the_stacks_list_reads_each_entry_on_its_own() {
    let p = parse(
        r#"{"dock": {"stacks": [
            {"known": "documents", "sort": "modified"},
            {"path": "D:\\Art", "name": "Art"},
            {"known": "music", "path": "E:\\Music", "sort": "name"},
            {"known": "nowhere", "path": "E:\\x"},
            {"name": "no folder"},
            "C:\\text",
            {"known": 4},
            {"known": "home", "sort": "newest", "name": ""}
        ]}}"#,
    )
    .unwrap();
    assert_eq!(
        p.settings.dock.stacks,
        [
            Stack {
                known: Some(KnownFolder::Documents),
                path: None,
                sort: StackSort::Modified,
                name: None
            },
            Stack {
                known: None,
                path: Some(r"D:\Art".into()),
                sort: StackSort::Added,
                name: Some("Art".into())
            },
            // `known` wins over `path` for the reader of the stack; both are kept in the file.
            Stack {
                known: Some(KnownFolder::Music),
                path: Some(r"E:\Music".into()),
                sort: StackSort::Name,
                name: None
            },
            Stack {
                known: Some(KnownFolder::Home),
                path: None,
                sort: StackSort::Added,
                name: None
            },
        ]
    );
    // Four dropped entries and one bad `sort`, each with its own line.
    assert_eq!(p.warnings.len(), 5, "{:?}", p.warnings);
    for (i, why) in [
        (3, "unknown folder \"nowhere\""),
        (4, "needs a \"known\" or a \"path\""),
        (5, "expected an object"),
        (6, "\"known\" must be a folder name"),
    ] {
        let want = format!("dock.stacks[{i}]: {why}");
        assert!(
            p.warnings
                .iter()
                .any(|w| w.starts_with(&want) && w.ends_with("entry dropped")),
            "{want}: {:?}",
            p.warnings
        );
    }
    assert!(p
        .warnings
        .iter()
        .any(|w| w.starts_with("dock.stacks[7]: \"sort\": expected one of added, modified, name")));
}

#[test]
fn a_missing_stacks_key_is_the_default_and_an_empty_list_is_the_users() {
    assert_eq!(parse("{}").unwrap().settings.dock.stacks, default_stacks());
    let empty = parse(r#"{"dock": {"stacks": []}}"#).unwrap();
    assert!(empty.settings.dock.stacks.is_empty() && empty.warnings.is_empty());
    let mut s = Settings::default();
    s.dock.stacks.clear();
    assert_eq!(at(&to_value(&s), "dock.stacks"), Some(&json!([])));
    assert_eq!(parse(&to_json(&s)).unwrap().settings, s);
    // Not a list: the default, with a warning.
    let bad = read("dock", "stacks", r#""downloads""#);
    assert_eq!(bad.settings.dock.stacks, default_stacks());
    assert_eq!(bad.warnings.len(), 1, "{:?}", bad.warnings);
    assert!(bad.warnings[0].starts_with("dock.stacks:"));
}

#[test]
fn a_stack_survives_a_round_trip_with_every_field() {
    for stack in [
        Stack::of_known(KnownFolder::Downloads),
        Stack {
            known: Some(KnownFolder::Videos),
            path: Some(r"C:\Videos".into()),
            sort: StackSort::Modified,
            name: Some("Clips".into()),
        },
        Stack {
            known: None,
            path: Some(r"\\server\share\Scans".into()),
            sort: StackSort::Name,
            name: None,
        },
    ] {
        let (back, notes) = Stack::parse(&stack.to_value()).unwrap();
        assert_eq!(back, stack);
        assert!(notes.is_empty());
    }
    for name in KnownFolder::NAMES {
        let k = KnownFolder::from_name(name).unwrap();
        assert_eq!(Stack::of_known(k).to_value()["known"], json!(name));
    }
    assert_eq!(
        KnownFolder::NAMES,
        [
            "downloads",
            "documents",
            "desktop",
            "pictures",
            "music",
            "videos",
            "home"
        ]
    );
}

#[test]
fn the_change_report_names_each_extras_key_and_the_stacks_as_one() {
    let a = Settings::default();
    let mut b = a.clone();
    b.dock.stacks.push(Stack::of_known(KnownFolder::Desktop));
    b.dock.stacks[0].sort = StackSort::Name;
    assert_eq!(changed_keys(&a, &b), ["dock.stacks"]);

    let mut c = a.clone();
    c.dock.jump_lists = false;
    c.dock.jump_list_items = 2;
    c.dock.stack_items = 30;
    c.dock.recycle_bin = false;
    c.hot_corners.top_left = CornerAction::Lock;
    c.hot_corners.top_right = CornerAction::TaskView;
    c.hot_corners.bottom_left = CornerAction::Screensaver;
    c.hot_corners.bottom_right = CornerAction::ActionCenter;
    c.hot_corners.delay_ms = 0;
    assert_eq!(
        changed_keys(&a, &c),
        [
            "dock.jump_list_items",
            "dock.jump_lists",
            "dock.recycle_bin",
            "dock.stack_items",
            "hot_corners.bottom_left",
            "hot_corners.bottom_right",
            "hot_corners.delay_ms",
            "hot_corners.top_left",
            "hot_corners.top_right",
        ]
    );
}

#[test]
fn a_write_adds_the_stacks_and_corner_keys_and_keeps_the_rest() {
    let mut file =
        serde_json::from_str::<Obj>(r#"{"dock": {"icon_px": 1}, "extra": true}"#).unwrap();
    let old = Settings::default();
    let mut new = old.clone();
    new.dock.stacks = vec![Stack::of_known(KnownFolder::Pictures)];
    new.hot_corners.bottom_right = CornerAction::ShowDesktop;
    apply_changes(&mut file, &old, &new, &[]);
    assert_eq!(
        Value::Object(file),
        json!({
            "extra": true,
            "dock": {"icon_px": 1, "stacks": [{"known": "pictures", "sort": "added"}]},
            "hot_corners": {"bottom_right": "show_desktop"},
        })
    );
}
