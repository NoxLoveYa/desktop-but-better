use super::*;
use crate::{
    DockMonitor, DockSpace, GlassMode, HoverEffect, LabelStyle, LabelWeight, Monitors, Scheme,
};

fn pin(aumid: Option<&str>, path: Option<&str>) -> Pin {
    Pin {
        aumid: aumid.map(Into::into),
        path: path.map(Into::into),
        ..Pin::default()
    }
}

#[test]
fn defaults_match_the_table() {
    let s = Settings::default();
    assert_eq!(s.glass.mode, GlassMode::Dwm);
    assert_eq!(s.glass.appearance, 0.5);
    assert_eq!(s.glass.scheme, Scheme::Auto);
    assert_eq!(s.glass.opacity, 1.0);
    assert!(
        s.top_bar.enabled
            && s.top_bar.window_title
            && s.top_bar.notification_icon
            && s.top_bar.volume
            && s.top_bar.network
            && s.top_bar.battery
    );
    assert_eq!(s.top_bar.height_px, 37);
    assert!(s.dock.enabled && s.dock.label && s.dock.show_running && !s.dock.pins_imported);
    assert!(!s.dock.start_button, "the Start button is off by default");
    assert_eq!((s.dock.height_px, s.dock.icon_px), (79, 56));
    assert_eq!(
        (s.dock.gap_px, s.dock.padding_px, s.dock.bottom_gap_px),
        (8, 18, 6)
    );
    assert_eq!(s.dock.space, DockSpace::Reserve);
    assert_eq!(s.dock.monitor, DockMonitor::Primary);
    assert_eq!(s.dock.hover_effect, HoverEffect::Magnify);
    assert_eq!(s.dock.magnification, 1.6);
    assert!(s.dock.pinned.is_empty());
    assert_eq!(
        (s.clock.format.as_str(), s.clock.seconds),
        ("system", false)
    );
    assert_eq!(s.monitors, Monitors::All);
    assert!(!s.start_at_signin);
}

#[test]
fn empty_object_gives_defaults_without_warnings() {
    let p = parse("{}").unwrap();
    assert_eq!(p.settings, Settings::default());
    assert!(p.warnings.is_empty());
}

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
    apply_changes(&mut root, &Settings::default(), &one.settings);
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

#[test]
fn defaults_survive_a_round_trip() {
    let text = to_json(&Settings::default());
    let p = parse(&text).unwrap();
    assert_eq!(p.settings, Settings::default());
    assert!(p.warnings.is_empty());
}

#[test]
fn every_key_survives_a_round_trip() {
    let mut s = Settings::default();
    s.glass.mode = GlassMode::Refraction;
    s.glass.appearance = 0.25;
    s.glass.scheme = Scheme::Dark;
    s.glass.opacity = 0.8;
    s.glass.edge_dark = 0.3;
    s.top_bar = TopBar {
        enabled: false,
        scale: 1.25,
        height_px: 40,
        window_title: false,
        notification_icon: false,
        volume: false,
        network: false,
        battery: false,
        tray: true,
        tray_expanded: TrayExpanded {
            default: true,
            monitors: [(r"\\.\DISPLAY2".to_string(), false)].into_iter().collect(),
        },
        background: true,
        background_opacity: 35,
        item_background: ItemBackground {
            windows: true,
            app: true,
            clock: false,
            tray: true,
            volume: true,
            network: false,
            battery: true,
            bell: true,
        },
    };
    s.dock = Dock {
        enabled: false,
        scale: 0.9,
        height_px: 90,
        icon_px: 64,
        gap_px: 10,
        padding_px: 14,
        bottom_gap_px: 8,
        space: DockSpace::Autohide,
        monitor: DockMonitor::Follow,
        hover_effect: HoverEffect::Lift,
        magnification: 1.8,
        label: false,
        label_weight: LabelWeight::Bold,
        label_px: 16,
        label_shadow: false,
        label_style: LabelStyle::Pill,
        label_offset_px: 9,
        show_running: false,
        start_button: true,
        pinned: vec![
            Pin {
                aumid: Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into()),
                name: Some("Terminal".into()),
                ..Pin::default()
            },
            Pin {
                path: Some(r"C:\Program Files\App\app.exe".into()),
                args: Some("--x \"y\"".into()),
                ..Pin::default()
            },
        ],
        pins_imported: true,
        windows_pins: vec!["aumid:a!b".into(), r"path:c:\app\app.exe".into()],
        unpinned: vec!["aumid:x.y".into()],
    };
    s.clock = Clock {
        format: "HH:mm".into(),
        seconds: true,
    };
    s.monitors = Monitors::Primary;
    s.start_at_signin = true;
    let p = parse(&to_json(&s)).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert_eq!(p.settings, s);
}

#[test]
fn floats_print_short_and_do_not_drift() {
    let mut s = Settings::default();
    s.glass.appearance = 0.1;
    s.dock.magnification = 1.3;
    let text = to_json(&s);
    assert!(text.contains("\"appearance\": 0.1,"), "{text}");
    assert!(text.contains("\"magnification\": 1.3,"), "{text}");
    assert_eq!(parse(&text).unwrap().settings, s);
}

#[test]
fn unknown_keys_are_ignored() {
    let p = parse(
        r#"{"future": 1, "dock": {"icon_px": 60, "sparkle": true}, "glass": {"foo": "bar"}}"#,
    )
    .unwrap();
    assert_eq!(p.settings.dock.icon_px, 60);
    assert_eq!(p.settings.glass, Glass::default());
    assert!(p.warnings.is_empty());
}

#[test]
fn bad_values_fall_back_to_the_default_with_a_warning() {
    let p = parse(
        r#"{
                "glass": { "mode": "plasma", "appearance": "high", "scheme": 3 },
                "top_bar": { "enabled": "yes", "height_px": null },
                "dock": { "hover_effect": "spin", "label": 1, "pinned": 5, "icon_px": [] },
                "clock": { "format": "", "seconds": "no" },
                "monitors": "none",
                "start_at_signin": "true"
            }"#,
    )
    .unwrap();
    assert_eq!(p.settings, Settings::default());
    for key in [
        "glass.mode",
        "glass.appearance",
        "glass.scheme",
        "top_bar.enabled",
        "top_bar.height_px",
        "dock.hover_effect",
        "dock.label",
        "dock.pinned",
        "dock.icon_px",
        "clock.format",
        "clock.seconds",
        "monitors",
        "start_at_signin",
    ] {
        assert!(
            p.warnings.iter().any(|w| w.starts_with(&format!("{key}:"))),
            "no warning for {key}: {:?}",
            p.warnings
        );
    }
    assert_eq!(p.warnings.len(), 13);
}

#[test]
fn one_bad_value_does_not_touch_the_others() {
    let p =
        parse(r#"{"dock": {"icon_px": "big", "height_px": 100, "hover_effect": "grow"}}"#).unwrap();
    assert_eq!(p.settings.dock.icon_px, 56);
    assert_eq!(p.settings.dock.height_px, 100);
    assert_eq!(p.settings.dock.hover_effect, HoverEffect::Grow);
    assert_eq!(p.warnings.len(), 1);
}

#[test]
fn numbers_are_clamped_to_their_range() {
    let p = parse(
        r#"{"glass": {"appearance": 7, "opacity": -1},
                "top_bar": {"height_px": 500},
                "dock": {"icon_px": 1, "height_px": 1000, "magnification": 9.5}}"#,
    )
    .unwrap();
    assert_eq!(p.settings.glass.appearance, 1.0);
    assert_eq!(p.settings.glass.opacity, 0.0);
    assert_eq!(p.settings.top_bar.height_px, 64);
    assert_eq!(p.settings.dock.icon_px, 24);
    assert_eq!(p.settings.dock.height_px, 128);
    assert_eq!(p.settings.dock.magnification, 2.0);
    assert_eq!(p.warnings.len(), 6);
}

#[test]
fn the_scales_default_to_three_quarters_and_three_fifths_and_are_clamped() {
    let d = Settings::default();
    assert_eq!((d.top_bar.scale, d.dock.scale), (0.75, 0.6));
    // A file written before the keys existed (all px keys explicit) reads with the default scales.
    let p = parse(r#"{"top_bar": {"height_px": 37}, "dock": {"height_px": 79, "icon_px": 56}}"#)
        .unwrap();
    assert_eq!(
        (p.settings.top_bar.scale, p.settings.dock.scale),
        (0.75, 0.6)
    );
    assert!(p.warnings.is_empty());
    let p = parse(r#"{"top_bar": {"scale": 9}, "dock": {"scale": 0.1}}"#).unwrap();
    assert_eq!(
        (p.settings.top_bar.scale, p.settings.dock.scale),
        (1.5, 0.4)
    );
    assert_eq!(p.warnings.len(), 2);
    let p = parse(r#"{"top_bar": {"scale": "big"}, "dock": {"scale": null}}"#).unwrap();
    assert_eq!(
        (p.settings.top_bar.scale, p.settings.dock.scale),
        (0.75, 0.6)
    );
    assert!(
        p.warnings.iter().any(|w| w.starts_with("top_bar.scale:"))
            && p.warnings.iter().any(|w| w.starts_with("dock.scale:"))
    );
    assert_eq!(
        changed_keys(&d, &parse(r#"{"dock": {"scale": 1}}"#).unwrap().settings),
        ["dock.scale"]
    );
}

#[test]
fn the_old_ui_scale_becomes_the_top_bar_scale_only() {
    let p = parse(r#"{"ui": {"scale": 1.2}}"#).unwrap();
    assert_eq!(
        (p.settings.top_bar.scale, p.settings.dock.scale),
        (1.2, 0.6)
    );
    assert!(p.warnings.is_empty());
    // A top_bar.scale in the file wins over the old key.
    let p = parse(r#"{"ui": {"scale": 1.2}, "top_bar": {"scale": 0.9}}"#).unwrap();
    assert_eq!(p.settings.top_bar.scale, 0.9);
    // The old key is clamped and checked like the new one.
    assert_eq!(
        parse(r#"{"ui": {"scale": 9}}"#)
            .unwrap()
            .settings
            .top_bar
            .scale,
        1.5
    );
    let p = parse(r#"{"ui": {"scale": "big"}}"#).unwrap();
    assert_eq!(p.settings.top_bar.scale, 0.75);
    assert!(p.warnings.iter().any(|w| w.starts_with("ui.scale:")));
}

#[test]
fn the_label_keys_default_to_the_old_look_and_are_parsed() {
    let d = Settings::default().dock;
    assert_eq!(
        (
            d.label_weight,
            d.label_px,
            d.label_shadow,
            d.label_style,
            d.label_offset_px
        ),
        (LabelWeight::Regular, 13, true, LabelStyle::Plain, 4)
    );
    let p = parse(
        r#"{"dock": {"label_weight": "semibold", "label_px": 18, "label_shadow": false, "label_style": "pill", "label_offset_px": 10}}"#,
    )
    .unwrap();
    let d = p.settings.dock;
    assert_eq!(
        (
            d.label_weight,
            d.label_px,
            d.label_shadow,
            d.label_style,
            d.label_offset_px
        ),
        (LabelWeight::Semibold, 18, false, LabelStyle::Pill, 10)
    );
    assert!(p.warnings.is_empty());
    // A number outside the range is clamped; a wrong name or type takes the default.
    let p = parse(r#"{"dock": {"label_px": 99, "label_offset_px": -5}}"#).unwrap();
    assert_eq!(
        (p.settings.dock.label_px, p.settings.dock.label_offset_px),
        (24, 0)
    );
    assert_eq!(p.warnings.len(), 2);
    let p = parse(r#"{"dock": {"label_px": 2}}"#).unwrap();
    assert_eq!(p.settings.dock.label_px, 9);
    let p = parse(r#"{"dock": {"label_weight": "heavy", "label_style": 1, "label_shadow": "no", "label_px": "big"}}"#).unwrap();
    assert_eq!(p.settings.dock, Dock::default());
    assert_eq!(p.warnings.len(), 4);
    assert_eq!(LabelWeight::NAMES, ["regular", "semibold", "bold"]);
    assert_eq!(LabelStyle::NAMES, ["plain", "pill"]);
    let mut s = Settings::default();
    s.dock.label_weight = LabelWeight::Bold;
    assert_eq!(
        changed_keys(&Settings::default(), &s),
        ["dock.label_weight"]
    );
}

#[test]
fn integers_accept_a_fractional_value_by_rounding() {
    let p = parse(r#"{"dock": {"icon_px": 56.6}}"#).unwrap();
    assert_eq!(p.settings.dock.icon_px, 57);
}

#[test]
fn a_section_that_is_not_an_object_takes_the_defaults() {
    let p = parse(r#"{"dock": [1], "glass": "x"}"#).unwrap();
    assert_eq!(p.settings, Settings::default());
    assert_eq!(p.warnings.len(), 2);
}

#[test]
fn pins_without_a_target_are_dropped() {
    let p = parse(r#"{"dock": {"pinned": [{"name": "x"}, 4, {"path": "a.exe"}, {"aumid": "A!B", "path": ""}]}}"#).unwrap();
    assert_eq!(
        p.settings.dock.pinned,
        vec![pin(None, Some("a.exe")), pin(Some("A!B"), None)]
    );
    assert_eq!(p.warnings.len(), 2);
}

#[test]
fn the_sync_record_keeps_only_non_empty_strings() {
    let p = parse(r#"{"dock": {"windows_pins": ["aumid:a", "", 3, "path:b"], "unpinned": 7}}"#)
        .unwrap();
    assert_eq!(p.settings.dock.windows_pins, ["aumid:a", "path:b"]);
    assert!(p.settings.dock.unpinned.is_empty());
    assert_eq!(p.warnings.len(), 1);
}

#[test]
fn text_that_is_not_an_object_is_an_error() {
    assert!(matches!(parse("[]"), Err(Error::NotObject)));
    assert!(matches!(parse("{\"dock\": "), Err(Error::Json(_))));
    assert!(matches!(parse(""), Err(Error::Json(_))));
}

#[test]
fn changed_keys_name_the_difference() {
    let a = Settings::default();
    let mut b = a.clone();
    assert!(changed_keys(&a, &b).is_empty());
    b.dock.icon_px = 60;
    b.glass.scheme = Scheme::Dark;
    b.dock.pinned.push(pin(None, Some("a.exe")));
    assert_eq!(
        changed_keys(&a, &b),
        ["dock.icon_px", "dock.pinned", "glass.scheme"]
    );
}

#[test]
fn apply_changes_writes_the_difference_and_keeps_everything_else() {
    let mut existing =
        serde_json::from_str::<Value>(r#"{"extra": 1, "dock": {"icon_px": 1, "sparkle": true}}"#)
            .unwrap();
    let old = Settings::default();
    let mut new = old.clone();
    new.dock.icon_px = 60;
    new.glass.scheme = Scheme::Dark;
    let Value::Object(e) = &mut existing else {
        panic!()
    };
    apply_changes(e, &old, &new);
    assert_eq!(
        *e,
        serde_json::from_str::<Obj>(
            r#"{"extra": 1, "dock": {"icon_px": 60, "sparkle": true}, "glass": {"scheme": "dark"}}"#
        )
        .unwrap()
    );
    // Nothing changed: nothing written.
    let mut empty = Obj::new();
    apply_changes(&mut empty, &old, &old);
    assert!(empty.is_empty());
}
