use serde_json::json;

use super::*;

#[test]
fn the_battery_item_is_on_by_default_and_a_file_can_turn_it_off() {
    // A settings file from before the battery item has no key for it: the item is on.
    let old = parse(r#"{"top_bar": {"volume": false}}"#).unwrap();
    assert!(
        old.settings.top_bar.battery && !old.settings.top_bar.volume && old.warnings.is_empty()
    );
    let off = parse(r#"{"top_bar": {"battery": false}}"#).unwrap();
    assert!(!off.settings.top_bar.battery && off.warnings.is_empty());
    assert_eq!(
        parse(&to_json(&off.settings)).unwrap().settings,
        off.settings,
        "round trip"
    );
    assert!(to_json(&off.settings).contains("\"battery\": false"));
    assert_eq!(
        changed_keys(&Settings::default(), &off.settings),
        ["top_bar.battery"]
    );
    let bad = parse(r#"{"top_bar": {"battery": "yes"}}"#).unwrap();
    assert!(
        bad.settings.top_bar.battery && !bad.warnings.is_empty(),
        "a wrong kind keeps the default and warns"
    );
}

#[test]
fn the_display_item_is_on_by_default_and_a_file_can_turn_it_off() {
    // A settings file from before the display item has no key for it: the item is on (docs/display-item.md D1).
    let old = parse(r#"{"top_bar": {"volume": false}}"#).unwrap();
    assert!(old.settings.top_bar.display && old.warnings.is_empty());
    assert!(parse("{}").unwrap().settings.top_bar.display);
    let off = parse(r#"{"top_bar": {"display": false}}"#).unwrap();
    assert!(!off.settings.top_bar.display && off.warnings.is_empty());
    assert_eq!(
        parse(&to_json(&off.settings)).unwrap().settings,
        off.settings,
        "round trip"
    );
    assert!(to_json(&off.settings).contains("\"display\": false"));
    assert_eq!(
        changed_keys(&Settings::default(), &off.settings),
        ["top_bar.display"]
    );
    let bad = parse(r#"{"top_bar": {"display": "yes"}}"#).unwrap();
    assert!(
        bad.settings.top_bar.display && !bad.warnings.is_empty(),
        "a wrong kind keeps the default and warns"
    );
    // The plate is off by default and has its own key.
    assert!(!Settings::default().top_bar.item_background.display);
    let plate = parse(r#"{"top_bar": {"item_background": {"display": true}}}"#).unwrap();
    assert!(plate.settings.top_bar.item_background.display && plate.warnings.is_empty());
    assert_eq!(
        changed_keys(&Settings::default(), &plate.settings),
        ["top_bar.item_background.display"]
    );
}

#[test]
fn the_tray_host_is_off_by_default_and_a_file_can_turn_it_on() {
    assert!(!Settings::default().top_bar.tray);
    // A file from before the tray host has no key for it: off.
    let old = parse(r#"{"top_bar": {"volume": false}}"#).unwrap();
    assert!(!old.settings.top_bar.tray && old.warnings.is_empty());
    let on = parse(r#"{"top_bar": {"tray": true}}"#).unwrap();
    assert!(on.settings.top_bar.tray && on.warnings.is_empty());
    assert_eq!(
        parse(&to_json(&on.settings)).unwrap().settings,
        on.settings,
        "round trip"
    );
    assert!(to_json(&on.settings).contains("\"tray\": true"));
    assert_eq!(
        changed_keys(&Settings::default(), &on.settings),
        ["top_bar.tray"]
    );
    let bad = parse(r#"{"top_bar": {"tray": 1}}"#).unwrap();
    assert!(
        !bad.settings.top_bar.tray && !bad.warnings.is_empty(),
        "a wrong kind keeps the default and warns"
    );
}

#[test]
fn the_tray_icons_start_collapsed_and_the_state_the_chevron_sets_round_trips() {
    const D1: &str = r"\\.\DISPLAY1";
    const D2: &str = r"\\.\DISPLAY2";
    assert!(!Settings::default().top_bar.tray_expanded.get(D1));
    let old = parse(r#"{"top_bar": {"tray": true}}"#).unwrap();
    assert!(
        !old.settings.top_bar.tray_expanded.get(D1) && old.warnings.is_empty(),
        "a file from before the inline icons: collapsed"
    );
    // The single bool of a file from before the per-monitor state is the default of every monitor.
    let open = parse(r#"{"top_bar": {"tray": true, "tray_expanded": true}}"#).unwrap();
    assert!(
        open.settings.top_bar.tray_expanded.get(D1)
            && open.settings.top_bar.tray_expanded.get(D2)
            && open.warnings.is_empty()
    );
    assert_eq!(
        parse(&to_json(&open.settings)).unwrap().settings,
        open.settings,
        "round trip"
    );
    assert!(
        to_json(&open.settings).contains("\"tray_expanded\": true"),
        "no entry of its own: the old form"
    );
    assert_eq!(
        changed_keys(&old.settings, &open.settings),
        ["top_bar.tray_expanded"]
    );
    let bad = parse(r#"{"top_bar": {"tray_expanded": "yes"}}"#).unwrap();
    assert!(
        !bad.settings.top_bar.tray_expanded.get(D1) && !bad.warnings.is_empty(),
        "a wrong kind keeps the default and warns"
    );
}

#[test]
fn the_tray_state_is_kept_per_monitor_and_a_device_name_with_dots_survives_the_file() {
    const D1: &str = r"\\.\DISPLAY1";
    const D2: &str = r"\\.\DISPLAY2";
    let one = parse(r#"{"top_bar": {"tray_expanded": {"\\\\.\\DISPLAY1": true}}}"#).unwrap();
    assert!(one.warnings.is_empty(), "{:?}", one.warnings);
    let t = &one.settings.top_bar.tray_expanded;
    assert!(
        t.get(D1) && !t.get(D2),
        "only the monitor that has the entry shows its icons"
    );
    assert_eq!(
        parse(&to_json(&one.settings)).unwrap().settings,
        one.settings,
        "round trip"
    );
    assert!(
        to_json(&one.settings).contains(r#""\\\\.\\DISPLAY1": true"#),
        "{}",
        to_json(&one.settings)
    );
    // The default of the old bool and an entry of one monitor that differs from it.
    let mut s = parse(r#"{"top_bar": {"tray_expanded": true}}"#)
        .unwrap()
        .settings;
    s.top_bar.tray_expanded.set(D2, false);
    assert!(s.top_bar.tray_expanded.get(D1) && !s.top_bar.tray_expanded.get(D2));
    assert!(to_json(&s).contains(r#""*": true"#));
    assert_eq!(
        parse(&to_json(&s)).unwrap().settings,
        s,
        "round trip with a default and an entry"
    );
    // The entries are one key for the change report, and a write replaces the whole value (the dots of the device name
    // are never taken for a section).
    assert_eq!(
        changed_keys(&Settings::default(), &one.settings),
        ["top_bar.tray_expanded"]
    );
    let mut root = Obj::new();
    apply_changes(&mut root, &Settings::default(), &one.settings, &[]);
    assert_eq!(
        root["top_bar"]["tray_expanded"][D1],
        Value::Bool(true),
        "{root:?}"
    );
    // Setting a monitor back to the default drops its entry.
    let mut t = one.settings.top_bar.tray_expanded.clone();
    t.set(D1, false);
    assert_eq!(t, TrayExpanded::default());
    // A value that is not a flag is dropped with a warning; the others stay.
    let mixed =
        parse(r#"{"top_bar": {"tray_expanded": {"\\\\.\\DISPLAY1": 1, "\\\\.\\DISPLAY2": true}}}"#)
            .unwrap();
    assert!(
        mixed.settings.top_bar.tray_expanded.get(D2)
            && !mixed.settings.top_bar.tray_expanded.get(D1)
    );
    assert_eq!(mixed.warnings.len(), 1);
}

#[test]
fn the_top_bar_background_is_off_at_70_percent_and_a_file_can_set_both() {
    let d = parse("{}").unwrap().settings.top_bar;
    assert!(!d.background && d.background_opacity == 70);
    let on = parse(r#"{"top_bar": {"background": true, "background_opacity": 40}}"#).unwrap();
    assert!(
        on.settings.top_bar.background
            && on.settings.top_bar.background_opacity == 40
            && on.warnings.is_empty()
    );
    assert_eq!(
        parse(&to_json(&on.settings)).unwrap().settings,
        on.settings,
        "round trip"
    );
    let text = to_json(&on.settings);
    assert!(
        text.contains("\"background\": true") && text.contains("\"background_opacity\": 40"),
        "{text}"
    );
    assert_eq!(
        changed_keys(&Settings::default(), &on.settings),
        ["top_bar.background", "top_bar.background_opacity"]
    );
    // Out of range is clamped with a warning; a wrong kind keeps the default.
    let wild = parse(r#"{"top_bar": {"background_opacity": 250, "background": "yes"}}"#).unwrap();
    assert_eq!(
        (
            wild.settings.top_bar.background,
            wild.settings.top_bar.background_opacity
        ),
        (false, 100)
    );
    assert_eq!(wild.warnings.len(), 2);
}

#[test]
fn the_element_backgrounds_are_off_by_default_and_each_one_has_its_own_key() {
    let d = parse("{}").unwrap();
    assert_eq!(
        d.settings.top_bar.item_background,
        ItemBackground::default()
    );
    assert!(!d.settings.top_bar.item_background.any() && d.warnings.is_empty());
    let on = parse(r#"{"top_bar": {"item_background": {"clock": true, "bell": true}}}"#).unwrap();
    let b = on.settings.top_bar.item_background;
    assert!(
        b.clock
            && b.bell
            && !b.windows
            && !b.app
            && !b.tray
            && !b.display
            && !b.volume
            && !b.network
            && !b.battery
            && b.any()
    );
    assert!(on.warnings.is_empty());
    assert_eq!(
        parse(&to_json(&on.settings)).unwrap().settings,
        on.settings,
        "round trip"
    );
    assert!(to_json(&on.settings).contains("\"item_background\""));
    assert_eq!(
        changed_keys(&Settings::default(), &on.settings),
        [
            "top_bar.item_background.bell",
            "top_bar.item_background.clock"
        ]
    );
    // Every key is a flag: a wrong kind keeps the default and warns under its full name; a section that is no object too.
    let bad = parse(r#"{"top_bar": {"item_background": {"windows": "yes"}}}"#).unwrap();
    assert!(!bad.settings.top_bar.item_background.windows);
    assert!(
        bad.warnings
            .iter()
            .any(|w| w.starts_with("top_bar.item_background.windows:")),
        "{:?}",
        bad.warnings
    );
    let not_object = parse(r#"{"top_bar": {"item_background": true}}"#).unwrap();
    assert_eq!(
        not_object.settings.top_bar.item_background,
        ItemBackground::default()
    );
    assert!(not_object
        .warnings
        .iter()
        .any(|w| w.starts_with("top_bar.item_background:")));
}

#[test]
fn dock_monitor_names_are_primary_follow_and_all() {
    for (name, want) in [
        ("primary", DockMonitor::Primary),
        ("follow", DockMonitor::Follow),
        ("all", DockMonitor::All),
    ] {
        let p = parse(&format!(r#"{{"dock": {{"monitor": "{name}"}}}}"#)).unwrap();
        assert_eq!(
            (p.settings.dock.monitor, p.warnings.is_empty()),
            (want, true),
            "{name}"
        );
        assert_eq!(
            parse(&to_json(&p.settings)).unwrap().settings.dock.monitor,
            want,
            "{name} round trip"
        );
    }
    let bad = parse(r#"{"dock": {"monitor": "both"}}"#).unwrap();
    assert_eq!(bad.settings.dock.monitor, DockMonitor::Primary);
    assert!(!bad.warnings.is_empty());
}

/// The keyboard, Bluetooth and stats keys (`docs/status-items-extra.md` 3.2): key, default, a value that differs.
fn status_keys() -> Vec<(&'static str, Value, Value)> {
    vec![
        ("top_bar.keyboard", json!(true), json!(false)),
        ("top_bar.keyboard_label", json!("code"), json!("name")),
        ("top_bar.bluetooth", json!(true), json!(false)),
        ("top_bar.stats", json!(false), json!(true)),
        ("top_bar.stats_cpu", json!(true), json!(false)),
        ("top_bar.stats_ram", json!(false), json!(true)),
        ("top_bar.stats_gpu", json!(true), json!(false)),
        ("top_bar.stats_gpu_temp", json!(true), json!(false)),
        ("top_bar.stats_net", json!(false), json!(true)),
        ("top_bar.stats_style", json!("text"), json!("graph")),
        ("top_bar.stats_interval", json!(2), json!(4)),
        (
            "top_bar.item_background.keyboard",
            json!(false),
            json!(true),
        ),
        (
            "top_bar.item_background.bluetooth",
            json!(false),
            json!(true),
        ),
        ("top_bar.item_background.stats", json!(false), json!(true)),
    ]
}

/// A file holding only the dotted `key` (under `top_bar`) set to `value`.
fn status_file(key: &str, value: &Value) -> String {
    let leaf = key.rsplit('.').next().unwrap();
    if key.contains("item_background") {
        json!({"top_bar": {"item_background": {leaf: value}}})
    } else {
        json!({"top_bar": {leaf: value}})
    }
    .to_string()
}

fn at<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(v, |v, part| v.get(part))
}

#[test]
fn the_status_keys_have_their_defaults_in_the_code_and_in_a_file_that_lacks_them() {
    let file = to_value(&Settings::default());
    for (key, default, _) in status_keys() {
        assert_eq!(at(&file, key), Some(&default), "{key}");
    }
    // An old settings file: the keyboard and Bluetooth items are on (they hide themselves with nothing to show), the
    // stats are off, the label is the code and the interval is two seconds.
    let old = parse(r#"{"top_bar": {"volume": false}}"#).unwrap();
    assert!(old.warnings.is_empty(), "{:?}", old.warnings);
    let t = old.settings.top_bar;
    assert!(t.keyboard && t.bluetooth && !t.stats);
    assert_eq!(t.keyboard_label, KeyboardLabel::Code);
    assert!(t.stats_cpu && t.stats_gpu && t.stats_gpu_temp && !t.stats_ram && !t.stats_net);
    assert_eq!((t.stats_style, t.stats_interval), (StatsStyle::Text, 2));
    assert_eq!(
        t.item_background,
        ItemBackground::default(),
        "no plate on the new items"
    );
}

#[test]
fn each_status_key_reads_round_trips_and_is_the_only_one_reported_changed() {
    for (key, _, other) in status_keys() {
        let p = parse(&status_file(key, &other)).unwrap();
        assert!(p.warnings.is_empty(), "{key}: {:?}", p.warnings);
        assert_eq!(at(&to_value(&p.settings), key), Some(&other), "{key}");
        assert_eq!(
            parse(&to_json(&p.settings)).unwrap().settings,
            p.settings,
            "{key}: round trip"
        );
        assert_eq!(
            changed_keys(&Settings::default(), &p.settings),
            [key],
            "{key}"
        );
        let mut root = Obj::new();
        apply_changes(&mut root, &Settings::default(), &p.settings, &[]);
        let want: Value = serde_json::from_str(&status_file(key, &other)).unwrap();
        assert_eq!(Value::Object(root), want, "{key}: written alone");
    }
}

#[test]
fn the_stats_interval_is_whole_seconds_clamped_to_one_to_five_with_a_warning() {
    for (raw, want, warned) in [
        ("1", 1, false),
        ("2", 2, false),
        ("5", 5, false),
        ("1.6", 2, false),
        ("0", 1, true),
        ("-3", 1, true),
        ("6", 5, true),
        ("60", 5, true),
    ] {
        let p = parse(&format!(r#"{{"top_bar": {{"stats_interval": {raw}}}}}"#)).unwrap();
        assert_eq!(p.settings.top_bar.stats_interval, want, "{raw}");
        assert_eq!(!p.warnings.is_empty(), warned, "{raw}: {:?}", p.warnings);
        if warned {
            assert_eq!(p.warnings.len(), 1, "{raw}");
            assert!(
                p.warnings[0].starts_with("top_bar.stats_interval:"),
                "{raw}"
            );
        }
    }
}

#[test]
fn an_unknown_label_or_style_and_a_wrong_kind_take_the_default_with_a_warning() {
    let bad = parse(
        r#"{"top_bar": {"keyboard_label": "long", "stats_style": "bars", "keyboard": "yes",
            "bluetooth": 1, "stats": null, "stats_cpu": "on", "stats_ram": 0, "stats_gpu": [],
            "stats_gpu_temp": {}, "stats_net": "no", "stats_interval": "fast",
            "item_background": {"keyboard": "on", "bluetooth": 1, "stats": "yes"}}}"#,
    )
    .unwrap();
    assert_eq!(bad.settings, Settings::default());
    for (key, _, _) in status_keys() {
        assert!(
            bad.warnings
                .iter()
                .any(|w| w.starts_with(&format!("{key}:"))),
            "no warning for {key}: {:?}",
            bad.warnings
        );
    }
    assert_eq!(bad.warnings.len(), status_keys().len());
    // Names are exact and lower case.
    let p = parse(r#"{"top_bar": {"keyboard_label": "Name"}}"#).unwrap();
    assert_eq!(p.settings.top_bar.keyboard_label, KeyboardLabel::Code);
    assert_eq!(p.warnings.len(), 1);
}

#[test]
fn the_label_and_style_read_every_name() {
    for (name, want) in [("code", KeyboardLabel::Code), ("name", KeyboardLabel::Name)] {
        let p = parse(&format!(r#"{{"top_bar": {{"keyboard_label": "{name}"}}}}"#)).unwrap();
        assert_eq!(
            (p.settings.top_bar.keyboard_label, p.warnings.len()),
            (want, 0)
        );
    }
    for (name, want) in [("text", StatsStyle::Text), ("graph", StatsStyle::Graph)] {
        let p = parse(&format!(r#"{{"top_bar": {{"stats_style": "{name}"}}}}"#)).unwrap();
        assert_eq!(
            (p.settings.top_bar.stats_style, p.warnings.len()),
            (want, 0)
        );
    }
}

#[test]
fn the_item_plate_check_sees_the_three_new_items() {
    for (i, plate) in [
        ItemBackground {
            keyboard: true,
            ..ItemBackground::default()
        },
        ItemBackground {
            bluetooth: true,
            ..ItemBackground::default()
        },
        ItemBackground {
            stats: true,
            ..ItemBackground::default()
        },
    ]
    .into_iter()
    .enumerate()
    {
        assert!(plate.any(), "plate {i}");
    }
    assert!(!ItemBackground::default().any());
}
