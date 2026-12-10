//! The rows of the dock extras (`docs/dock-extras.md` 7.1): jump lists, stacks, the Recycle Bin and the hot corners.

use dbb_config::{changed_keys, release_defaults, StackSort};

use super::*;

const CORNERS: [&str; 4] = [
    "hot_corners.top_left",
    "hot_corners.top_right",
    "hot_corners.bottom_left",
    "hot_corners.bottom_right",
];

#[test]
fn the_rows_sit_in_the_cards_the_spec_names() {
    for (key, page, card, label) in [
        (
            "dock.jump_lists",
            Page::Dock,
            "Menus",
            "Recent files and tasks in icon menus",
        ),
        (
            "dock.jump_list_items",
            Page::Dock,
            "Menus",
            "Items per section",
        ),
        ("dock.stack_items", Page::Dock, "Stacks", "Items shown"),
        ("dock.recycle_bin", Page::Dock, "Icons", "Recycle Bin"),
        (
            "hot_corners.top_left",
            Page::General,
            "Hot corners",
            "Top left",
        ),
        (
            "hot_corners.top_right",
            Page::General,
            "Hot corners",
            "Top right",
        ),
        (
            "hot_corners.bottom_left",
            Page::General,
            "Hot corners",
            "Bottom left",
        ),
        (
            "hot_corners.bottom_right",
            Page::General,
            "Hot corners",
            "Bottom right",
        ),
        (
            "hot_corners.delay_ms",
            Page::General,
            "Hot corners",
            "Delay",
        ),
    ] {
        let r = row_of(key).unwrap_or_else(|| panic!("{key} has no row"));
        assert_eq!((r.page, r.card, r.label), (page, card, label), "{key}");
    }
    // The stacks themselves are a list drawn by hand (Add, Remove), like the pinned apps.
    assert!(row_of("dock.stacks").is_none());
    assert_eq!(get(&Settings::default(), "dock.stacks"), None);
}

/// The cards of a page in order, each once (rows of one card are next to each other).
fn cards_of(page: Page) -> Vec<&'static str> {
    let mut cards: Vec<&str> = Vec::new();
    for r in rows_of(page) {
        if cards.last() != Some(&r.card) {
            cards.push(r.card);
        }
    }
    cards
}

#[test]
fn the_pages_keep_their_cards_together_and_the_new_cards_come_where_the_spec_says() {
    assert_eq!(
        cards_of(Page::Dock),
        [
            "Dock",
            "Icons",
            "Menus",
            "Stacks",
            "Indicators",
            "Name label",
            "Clicks"
        ]
    );
    assert_eq!(
        cards_of(Page::General),
        [
            "Startup",
            "Monitors",
            "Alt+Tab",
            "Admin windows",
            "Hot corners"
        ]
    );
    assert_eq!(
        cards_of(Page::Appearance),
        ["Glass", "Size", "Accent", "Motion"]
    );
}

#[test]
fn the_sliders_hold_the_config_ranges_and_round_to_whole_numbers() {
    for (key, num) in [
        ("dock.jump_list_items", range::DOCK_JUMP_LIST_ITEMS),
        ("dock.stack_items", range::DOCK_STACK_ITEMS),
        ("hot_corners.delay_ms", range::HOT_CORNER_DELAY_MS),
    ] {
        let Control::Slider {
            num: n, integer, ..
        } = row_of(key).unwrap().control
        else {
            panic!("{key} is a slider")
        };
        assert!(integer, "{key}");
        assert_eq!((n.min, n.max, n.default), (num.min, num.max, num.default));
        let mut s = Settings::default();
        assert!(set(&mut s, key, &Value::Num(1e6)));
        assert_eq!(get(&s, key), Some(Value::Num(num.max)), "{key}");
        assert!(set(&mut s, key, &Value::Num(-1e6)));
        assert_eq!(get(&s, key), Some(Value::Num(num.min)), "{key}");
        assert!(set(&mut s, key, &Value::Num(f64::NAN)));
        assert_eq!(get(&s, key), Some(Value::Num(num.default)), "{key}");
        assert!(!set(&mut s, key, &Value::Bool(true)), "{key}");
    }
    let mut s = Settings::default();
    assert!(set(&mut s, "dock.stack_items", &Value::Num(12.4)));
    assert_eq!(s.dock.stack_items, 12);
}

#[test]
fn the_corner_rows_offer_exactly_the_actions_and_not_the_switcher() {
    for key in CORNERS {
        let Control::Choice(opts) = row_of(key).unwrap().control else {
            panic!("{key} is a choice")
        };
        let names: Vec<&str> = opts.iter().map(|o| o.name).collect();
        assert_eq!(names, CornerAction::NAMES, "{key}");
        assert!(!names.contains(&"switcher"), "owner decision D8");
        assert!(opts.iter().all(|o| o.note.is_none()), "{key}");
        let mut s = Settings::default();
        assert_eq!(get(&s, key), Some(Value::Name("none".into())), "{key}");
        for opt in opts {
            assert!(set(&mut s, key, &Value::Name(opt.name.into())), "{key}");
            assert_eq!(get(&s, key), Some(Value::Name(opt.name.into())));
        }
        assert!(!set(&mut s, key, &Value::Name("switcher".into())), "{key}");
        assert!(!set(&mut s, key, &Value::Bool(true)), "{key}");
    }
}

#[test]
fn each_corner_row_changes_only_its_own_key() {
    let base = Settings::default();
    for key in CORNERS {
        let mut s = base.clone();
        assert!(set(&mut s, key, &Value::Name("lock".into())));
        assert_eq!(changed_keys(&base, &s), [key], "{key}");
    }
    let mut s = base.clone();
    assert!(set(&mut s, "hot_corners.delay_ms", &Value::Num(0.0)));
    assert_eq!(changed_keys(&base, &s), ["hot_corners.delay_ms"]);
}

#[test]
fn the_items_row_waits_for_the_jump_lists_switch() {
    let (switch, items) = (
        row_of("dock.jump_lists").unwrap(),
        row_of("dock.jump_list_items").unwrap(),
    );
    assert!(switch.gate.is_none());
    assert_eq!(
        items.gate.map(|g| (g.key, g.name)),
        Some(("dock.jump_lists", "true"))
    );
    let mut s = Settings::default();
    assert!(is_enabled(items, &s));
    assert!(set(&mut s, "dock.jump_lists", &Value::Bool(false)));
    assert!(!is_enabled(items, &s) && is_enabled(switch, &s));
}

#[test]
fn the_toggles_read_the_code_and_release_defaults_and_a_dock_row_leaves_the_stacks_alone() {
    for s in [Settings::default(), release_defaults()] {
        assert_eq!(get(&s, "dock.jump_lists"), Some(Value::Bool(true)));
        assert_eq!(get(&s, "dock.recycle_bin"), Some(Value::Bool(true)));
        assert_eq!(get(&s, "dock.jump_list_items"), Some(Value::Num(8.0)));
        assert_eq!(get(&s, "dock.stack_items"), Some(Value::Num(20.0)));
        assert_eq!(get(&s, "hot_corners.delay_ms"), Some(Value::Num(300.0)));
    }
    let mut s = Settings::default();
    s.dock.stacks[0].sort = StackSort::Name;
    let before = s.dock.stacks.clone();
    for key in ["dock.recycle_bin", "dock.jump_lists"] {
        assert!(set(&mut s, key, &Value::Bool(false)), "{key}");
        assert!(!set(&mut s, key, &Value::Num(1.0)), "{key}");
    }
    assert!(set(&mut s, "dock.stack_items", &Value::Num(60.0)));
    assert_eq!(s.dock.stacks, before);
    assert!(!s.dock.recycle_bin && !s.dock.jump_lists);
}
