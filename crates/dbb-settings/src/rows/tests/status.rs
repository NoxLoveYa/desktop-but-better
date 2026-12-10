//! The rows of the keyboard layout, Bluetooth and system stats items (`docs/status-items-extra.md` 3.2).

use dbb_config::changed_keys;

use super::*;

/// Every row: key, card, label.
const STATUS_ROWS: [(&str, &str, &str); 14] = [
    ("top_bar.keyboard", "Items", "Keyboard layout"),
    ("top_bar.keyboard_label", "Items", "Keyboard: label"),
    ("top_bar.bluetooth", "Items", "Bluetooth"),
    ("top_bar.stats", "Items", "System stats"),
    ("top_bar.stats_cpu", "Items", "Stats: CPU"),
    ("top_bar.stats_ram", "Items", "Stats: memory"),
    ("top_bar.stats_gpu", "Items", "Stats: GPU"),
    ("top_bar.stats_gpu_temp", "Items", "Stats: GPU temperature"),
    ("top_bar.stats_net", "Items", "Stats: network speed"),
    ("top_bar.stats_style", "Items", "Stats: show as"),
    ("top_bar.stats_interval", "Items", "Stats: update every"),
    (
        "top_bar.item_background.keyboard",
        "Backgrounds",
        "Keyboard layout",
    ),
    (
        "top_bar.item_background.bluetooth",
        "Backgrounds",
        "Bluetooth",
    ),
    (
        "top_bar.item_background.stats",
        "Backgrounds",
        "System stats",
    ),
];

/// The rows that wait for a switch: key and the switch.
const GATED: [(&str, &str); 8] = [
    ("top_bar.keyboard_label", "top_bar.keyboard"),
    ("top_bar.stats_cpu", "top_bar.stats"),
    ("top_bar.stats_ram", "top_bar.stats"),
    ("top_bar.stats_gpu", "top_bar.stats"),
    ("top_bar.stats_gpu_temp", "top_bar.stats"),
    ("top_bar.stats_net", "top_bar.stats"),
    ("top_bar.stats_style", "top_bar.stats"),
    ("top_bar.stats_interval", "top_bar.stats"),
];

#[test]
fn every_status_key_has_a_row_on_the_top_bar_page_with_its_card_and_label() {
    for (key, card, label) in STATUS_ROWS {
        let r = row_of(key).unwrap_or_else(|| panic!("{key} has no row"));
        assert_eq!(
            (r.page, r.card, r.label),
            (Page::TopBar, card, label),
            "{key}"
        );
        assert!(
            !r.hint.is_empty() || key.starts_with("top_bar.item"),
            "{key}"
        );
    }
}

#[test]
fn the_defaults_are_the_owner_decisions() {
    let s = Settings::default();
    let yes = Some(Value::Bool(true));
    let no = Some(Value::Bool(false));
    let name = |n: &str| Some(Value::Name(n.into()));
    for (key, want) in [
        ("top_bar.keyboard", yes.clone()),
        ("top_bar.keyboard_label", name("code")),
        ("top_bar.bluetooth", yes.clone()),
        ("top_bar.stats", no.clone()),
        ("top_bar.stats_cpu", yes.clone()),
        ("top_bar.stats_ram", no.clone()),
        ("top_bar.stats_gpu", yes.clone()),
        ("top_bar.stats_gpu_temp", yes),
        ("top_bar.stats_net", no.clone()),
        ("top_bar.stats_style", name("text")),
        ("top_bar.stats_interval", Some(Value::Num(2.0))),
        ("top_bar.item_background.keyboard", no.clone()),
        ("top_bar.item_background.bluetooth", no.clone()),
        ("top_bar.item_background.stats", no),
    ] {
        assert_eq!(get(&s, key), want, "{key}");
    }
}

#[test]
fn a_status_row_changes_only_its_own_key() {
    let base = Settings::default();
    for (key, v) in [
        ("top_bar.keyboard", Value::Bool(false)),
        ("top_bar.keyboard_label", Value::Name("name".into())),
        ("top_bar.bluetooth", Value::Bool(false)),
        ("top_bar.stats", Value::Bool(true)),
        ("top_bar.stats_cpu", Value::Bool(false)),
        ("top_bar.stats_ram", Value::Bool(true)),
        ("top_bar.stats_gpu", Value::Bool(false)),
        ("top_bar.stats_gpu_temp", Value::Bool(false)),
        ("top_bar.stats_net", Value::Bool(true)),
        ("top_bar.stats_style", Value::Name("graph".into())),
        ("top_bar.stats_interval", Value::Num(4.0)),
        ("top_bar.item_background.keyboard", Value::Bool(true)),
        ("top_bar.item_background.bluetooth", Value::Bool(true)),
        ("top_bar.item_background.stats", Value::Bool(true)),
    ] {
        let mut s = base.clone();
        assert!(set(&mut s, key, &v), "{key}: {v:?} refused");
        assert_eq!(changed_keys(&base, &s), [key], "{key}");
        assert_eq!(get(&s, key), Some(v), "{key}");
    }
}

#[test]
fn the_choices_offer_every_name_and_refuse_the_rest() {
    let labels = |key: &str| {
        let Control::Choice(opts) = row_of(key).unwrap().control else {
            panic!("{key} is a choice")
        };
        opts.iter().map(|o| (o.name, o.label)).collect::<Vec<_>>()
    };
    assert_eq!(
        labels("top_bar.keyboard_label"),
        [("code", "Code (FR)"), ("name", "Layout name")]
    );
    assert_eq!(
        labels("top_bar.stats_style"),
        [("text", "Numbers"), ("graph", "Graphs")]
    );
    let mut s = Settings::default();
    for key in ["top_bar.keyboard_label", "top_bar.stats_style"] {
        assert!(!set(&mut s, key, &Value::Name("tiny".into())), "{key}");
        assert!(!set(&mut s, key, &Value::Bool(true)), "{key}");
    }
    assert_eq!(s, Settings::default());
}

#[test]
fn the_interval_slider_is_whole_seconds_from_one_to_five_and_clamps() {
    let Control::Slider {
        num,
        integer,
        unit,
        decimals,
        ends,
    } = row_of("top_bar.stats_interval").unwrap().control
    else {
        panic!("a slider")
    };
    assert_eq!(
        (num.min, num.max, num.default),
        (1.0, 5.0, 2.0),
        "the config's range"
    );
    assert_eq!((integer, unit, decimals, ends), (true, " s", 0, None));
    let mut s = Settings::default();
    assert!(set(&mut s, "top_bar.stats_interval", &Value::Num(99.0)));
    assert_eq!(s.top_bar.stats_interval, 5);
    assert!(set(&mut s, "top_bar.stats_interval", &Value::Num(-4.0)));
    assert_eq!(s.top_bar.stats_interval, 1);
    assert!(set(&mut s, "top_bar.stats_interval", &Value::Num(2.6)));
    assert_eq!(s.top_bar.stats_interval, 3);
    assert!(!set(&mut s, "top_bar.stats_interval", &Value::Bool(true)));
    assert_eq!(s.top_bar.stats_interval, 3);
}

#[test]
fn the_dependent_rows_wait_for_their_item_and_the_items_never_do() {
    for (key, switch) in GATED {
        let row = row_of(key).unwrap();
        let gate = row.gate.unwrap_or_else(|| panic!("{key} has no gate"));
        assert_eq!((gate.key, gate.name), (switch, "true"), "{key}");
        let mut s = Settings::default();
        let open_by_default = is_enabled(row, &s);
        assert!(
            set(&mut s, switch, &Value::Bool(!open_by_default)),
            "{switch}"
        );
        assert_ne!(
            is_enabled(row, &s),
            open_by_default,
            "{key} follows {switch}"
        );
        assert!(
            is_enabled(row_of(switch).unwrap(), &s),
            "{switch} itself stays usable"
        );
    }
    // The stats rows are shut until the item is on, the label row open while the keyboard item is.
    let s = Settings::default();
    assert!(!is_enabled(row_of("top_bar.stats_cpu").unwrap(), &s));
    assert!(is_enabled(row_of("top_bar.keyboard_label").unwrap(), &s));
    for key in [
        "top_bar.keyboard",
        "top_bar.bluetooth",
        "top_bar.stats",
        "top_bar.item_background.keyboard",
        "top_bar.item_background.bluetooth",
        "top_bar.item_background.stats",
    ] {
        assert!(row_of(key).unwrap().gate.is_none(), "{key}");
    }
}
