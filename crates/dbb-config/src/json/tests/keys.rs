//! The keys of the media item, the setting presets and the window switcher: defaults, round trip, clamping, bad
//! values and the change report.

use serde_json::json;

use super::*;
use crate::check_date_format;

/// Every new key with its default, as the dotted key and the JSON value of `to_value`.
fn defaults() -> Vec<(&'static str, Value)> {
    vec![
        ("top_bar.media", json!(true)),
        ("top_bar.media_artist", json!(true)),
        ("top_bar.media_cover", json!(true)),
        ("top_bar.media_volume", json!(true)),
        ("top_bar.item_background.media", json!(false)),
        ("glass.blur", json!(1.0)),
        ("glass.refraction", json!(1.0)),
        ("dock.corner_radius", json!(0.375)),
        ("dock.indicator_style", json!("bar")),
        ("dock.indicator_color", json!("ink")),
        ("dock.magnify_spread", json!(2.5)),
        ("dock.reveal_zone_px", json!(8)),
        ("dock.bounce", json!(true)),
        ("dock.multi_window_click", json!("list")),
        ("dock.hover_previews", json!(true)),
        ("clock.date_format", json!("ddd d MMM")),
        ("motion.animations", json!(true)),
        ("motion.speed", json!(1.0)),
        ("motion.fps_ratio", json!({"*": 1.0})),
        ("accent.color", json!("default")),
        ("accent.highlights", json!(false)),
        ("switcher.enabled", json!(false)),
        ("switcher.in_fullscreen", json!(false)),
        ("apps.admin_windows", json!(false)),
    ]
}

fn at<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(v, |v, part| v.get(part))
}

/// The settings that a file with only `key: value` gives, and the warnings.
fn read(section: &str, key: &str, value: &str) -> Parsed {
    parse(&format!(r#"{{"{section}": {{"{key}": {value}}}}}"#)).unwrap()
}

#[test]
fn every_new_key_is_written_with_its_default() {
    let file = to_value(&Settings::default());
    for (key, want) in defaults() {
        assert_eq!(at(&file, key), Some(&want), "{key}");
    }
}

#[test]
fn a_file_without_the_new_keys_reads_as_before() {
    let p = parse(
        r#"{"dock": {"icon_px": 60}, "clock": {"format": "HH:mm"}, "top_bar": {"volume": false}}"#,
    )
    .unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let s = p.settings;
    assert!(s.top_bar.media && s.top_bar.media_artist && s.top_bar.media_cover);
    assert!(s.top_bar.media_volume);
    assert!(!s.top_bar.item_background.media);
    assert_eq!((s.glass.blur, s.glass.refraction), (1.0, 1.0));
    assert_eq!(s.dock.corner_radius, 0.375);
    assert_eq!(s.dock.magnify_spread, 2.5);
    assert_eq!(s.dock.reveal_zone_px, 8);
    assert!(s.dock.bounce);
    assert_eq!(s.dock.indicator_style, IndicatorStyle::Bar);
    assert_eq!(s.dock.indicator_color, IndicatorColor::Ink);
    assert_eq!(s.dock.multi_window_click, MultiWindowClick::List);
    assert!(s.dock.hover_previews);
    assert_eq!(s.clock.date_format, "ddd d MMM");
    assert_eq!(s.motion, Motion::default());
    assert_eq!(s.accent.color, AccentColor::Default);
    assert!(!s.accent.highlights);
    assert_eq!(s.switcher, Switcher::default());
    assert!(
        !s.apps.admin_windows,
        "the administrator helper is off unless asked for"
    );
}

#[test]
fn the_new_numbers_are_clamped_with_a_warning() {
    for (section, key, raw, want) in [
        ("glass", "blur", "9", 2.0),
        ("glass", "blur", "-1", 0.0),
        ("glass", "refraction", "2.5", 2.0),
        ("dock", "corner_radius", "0.1", 0.25),
        ("dock", "corner_radius", "0.9", 0.5),
        ("dock", "magnify_spread", "0.2", 1.5),
        ("dock", "magnify_spread", "10", 4.0),
        ("motion", "speed", "0.1", 0.5),
        ("motion", "speed", "8", 2.0),
    ] {
        let p = read(section, key, raw);
        let got = match (section, key) {
            ("glass", "blur") => p.settings.glass.blur,
            ("glass", "refraction") => p.settings.glass.refraction,
            ("dock", "corner_radius") => p.settings.dock.corner_radius,
            ("dock", "magnify_spread") => p.settings.dock.magnify_spread,
            _ => p.settings.motion.speed,
        };
        assert_eq!(got, want, "{section}.{key} = {raw}");
        assert_eq!(
            p.warnings.len(),
            1,
            "{section}.{key} = {raw}: {:?}",
            p.warnings
        );
        assert!(p.warnings[0].starts_with(&format!("{section}.{key}:")));
    }
}

#[test]
fn the_reveal_zone_is_a_whole_number_of_pixels_clamped_to_its_range() {
    for (raw, want, warned) in [
        ("1", 1, false),
        ("8", 8, false),
        ("40", 40, false),
        ("0", 1, true),
        ("120", 40, true),
    ] {
        let p = read("dock", "reveal_zone_px", raw);
        assert_eq!(p.settings.dock.reveal_zone_px, want, "{raw}");
        assert_eq!(!p.warnings.is_empty(), warned, "{raw}: {:?}", p.warnings);
    }
}

#[test]
fn wrong_types_and_unknown_names_take_the_default_with_a_warning() {
    let p = parse(
        r#"{
            "top_bar": {"media": "yes", "media_artist": 1, "media_cover": null,
                        "media_volume": "loud", "item_background": {"media": "on"}},
            "glass": {"blur": "soft", "refraction": true},
            "dock": {"corner_radius": [], "indicator_style": "star", "indicator_color": 3,
                     "magnify_spread": "wide", "reveal_zone_px": "big", "bounce": "no", "multi_window_click": "cycle",
                     "hover_previews": "yes"},
            "clock": {"date_format": 5},
            "motion": {"animations": 1, "speed": "fast", "fps_ratio": "half"},
            "accent": {"color": "orange", "highlights": "yes"},
            "switcher": {"enabled": "yes", "in_fullscreen": 1},
            "apps": {"admin_windows": "yes"}
        }"#,
    )
    .unwrap();
    assert_eq!(p.settings, Settings::default());
    for (key, _) in defaults() {
        assert!(
            p.warnings.iter().any(|w| w.starts_with(&format!("{key}:"))),
            "no warning for {key}: {:?}",
            p.warnings
        );
    }
    assert_eq!(p.warnings.len(), defaults().len());
}

#[test]
fn the_new_choices_read_every_name_and_no_other() {
    for (name, want) in [
        ("bar", IndicatorStyle::Bar),
        ("dot", IndicatorStyle::Dot),
        ("none", IndicatorStyle::None),
    ] {
        let p = read("dock", "indicator_style", &format!("\"{name}\""));
        assert_eq!(p.settings.dock.indicator_style, want);
        assert!(p.warnings.is_empty());
    }
    for (name, want) in [
        ("ink", IndicatorColor::Ink),
        ("accent", IndicatorColor::Accent),
    ] {
        let p = read("dock", "indicator_color", &format!("\"{name}\""));
        assert_eq!(p.settings.dock.indicator_color, want);
    }
    for (name, want) in [
        ("list", MultiWindowClick::List),
        ("recent", MultiWindowClick::Recent),
    ] {
        let p = read("dock", "multi_window_click", &format!("\"{name}\""));
        assert_eq!(p.settings.dock.multi_window_click, want);
    }
    // Names are exact and lower case.
    let p = read("dock", "multi_window_click", "\"Recent\"");
    assert_eq!(p.settings.dock.multi_window_click, MultiWindowClick::List);
    assert_eq!(p.warnings.len(), 1);
}

#[test]
fn accent_color_reads_the_three_forms_and_writes_lower_case() {
    for (raw, want) in [
        ("default", AccentColor::Default),
        ("system", AccentColor::System),
        ("#FF8800", AccentColor::Rgb([255, 136, 0])),
        ("#3d7bff", AccentColor::Rgb([0x3d, 0x7b, 0xff])),
    ] {
        let p = read("accent", "color", &format!("\"{raw}\""));
        assert_eq!(p.settings.accent.color, want, "{raw}");
        assert!(p.warnings.is_empty(), "{raw}");
    }
    for bad in ["", "#fff", "#12345g", "ff8800", " system", "#ff8800 "] {
        let p = read("accent", "color", &format!("\"{bad}\""));
        assert_eq!(p.settings.accent.color, AccentColor::Default, "{bad:?}");
        assert_eq!(p.warnings.len(), 1, "{bad:?}");
    }
    let mut s = Settings::default();
    s.accent.color = AccentColor::Rgb([0xAB, 0xCD, 0xEF]);
    assert_eq!(at(&to_value(&s), "accent.color"), Some(&json!("#abcdef")));
}

#[test]
fn the_date_format_is_trimmed_and_checked() {
    for (raw, want) in [
        ("ddd d MMM", "ddd d MMM"),
        ("  dddd d MMMM ", "dddd d MMMM"),
        ("none", "none"),
        ("d", "d"),
        (
            "12345678901234567890123456789012",
            "12345678901234567890123456789012",
        ),
    ] {
        let p = read("clock", "date_format", &format!("\"{raw}\""));
        assert_eq!(p.settings.clock.date_format, want, "{raw:?}");
        assert!(p.warnings.is_empty(), "{raw:?}");
    }
    // Empty means the default, quietly.
    for raw in ["\"\"", "\"   \""] {
        let p = read("clock", "date_format", raw);
        assert_eq!(p.settings.clock.date_format, "ddd d MMM");
        assert!(p.warnings.is_empty(), "{raw}");
    }
    // Too long (33 characters) or a control character: the default, with a warning.
    for raw in [
        "\"123456789012345678901234567890123\"",
        "\"d\\td\"",
        "\"d\\nMMM\"",
    ] {
        let p = read("clock", "date_format", raw);
        assert_eq!(p.settings.clock.date_format, "ddd d MMM", "{raw}");
        assert_eq!(p.warnings.len(), 1, "{raw}");
        assert!(p.warnings[0].starts_with("clock.date_format:"));
    }
    // 32 characters that take more than one byte each are still 32 characters.
    let wide = "é".repeat(32);
    assert_eq!(check_date_format(&wide), Some(wide.as_str()));
}

#[test]
fn changed_keys_report_each_new_key() {
    fn change(f: impl FnOnce(&mut Settings)) -> Vec<String> {
        let old = Settings::default();
        let mut new = old.clone();
        f(&mut new);
        changed_keys(&old, &new)
    }
    assert_eq!(change(|s| s.top_bar.media = false), ["top_bar.media"]);
    assert_eq!(
        change(|s| s.top_bar.media_artist = false),
        ["top_bar.media_artist"]
    );
    assert_eq!(
        change(|s| s.top_bar.media_cover = false),
        ["top_bar.media_cover"]
    );
    assert_eq!(
        change(|s| s.top_bar.media_volume = false),
        ["top_bar.media_volume"]
    );
    assert_eq!(
        change(|s| s.top_bar.item_background.media = true),
        ["top_bar.item_background.media"]
    );
    assert_eq!(change(|s| s.glass.blur = 0.5), ["glass.blur"]);
    assert_eq!(change(|s| s.glass.refraction = 1.5), ["glass.refraction"]);
    assert_eq!(
        change(|s| s.dock.corner_radius = 0.3),
        ["dock.corner_radius"]
    );
    assert_eq!(
        change(|s| s.dock.indicator_style = IndicatorStyle::None),
        ["dock.indicator_style"]
    );
    assert_eq!(
        change(|s| s.dock.indicator_color = IndicatorColor::Accent),
        ["dock.indicator_color"]
    );
    assert_eq!(
        change(|s| s.dock.magnify_spread = 3.0),
        ["dock.magnify_spread"]
    );
    assert_eq!(
        change(|s| s.dock.reveal_zone_px = 20),
        ["dock.reveal_zone_px"]
    );
    assert_eq!(change(|s| s.dock.bounce = false), ["dock.bounce"]);
    assert_eq!(
        change(|s| s.dock.multi_window_click = MultiWindowClick::Recent),
        ["dock.multi_window_click"]
    );
    assert_eq!(
        change(|s| s.dock.hover_previews = false),
        ["dock.hover_previews"]
    );
    assert_eq!(
        change(|s| s.clock.date_format = "d MMM".into()),
        ["clock.date_format"]
    );
    assert_eq!(
        change(|s| s.motion.animations = false),
        ["motion.animations"]
    );
    assert_eq!(change(|s| s.motion.speed = 2.0), ["motion.speed"]);
    assert_eq!(
        change(|s| s.accent.color = AccentColor::System),
        ["accent.color"]
    );
    assert_eq!(
        change(|s| s.accent.highlights = true),
        ["accent.highlights"]
    );
    assert_eq!(change(|s| s.switcher.enabled = true), ["switcher.enabled"]);
    assert_eq!(
        change(|s| s.switcher.in_fullscreen = true),
        ["switcher.in_fullscreen"]
    );
    assert_eq!(
        change(|s| s.apps.admin_windows = true),
        ["apps.admin_windows"]
    );
}

#[test]
fn the_admin_helper_key_reads_true_and_writes_only_when_it_changes() {
    let p = read("apps", "admin_windows", "true");
    assert!(p.settings.apps.admin_windows && p.warnings.is_empty());
    let old = Settings::default();
    let mut new = old.clone();
    new.apps.admin_windows = true;
    let mut root = Obj::new();
    apply_changes(&mut root, &old, &new, &[]);
    assert_eq!(
        Value::Object(root),
        json!({"apps": {"admin_windows": true}})
    );
    // Written back as a default, it is the quiet "off".
    assert_eq!(
        at(&to_value(&Settings::default()), "apps.admin_windows"),
        Some(&json!(false))
    );
}

#[test]
fn a_new_key_is_written_into_the_file_only_when_it_changes() {
    let old = Settings::default();
    let mut new = old.clone();
    new.motion.speed = 1.5;
    new.switcher.enabled = true;
    let mut root = Obj::new();
    apply_changes(&mut root, &old, &new, &[]);
    assert_eq!(
        Value::Object(root),
        json!({"motion": {"speed": 1.5}, "switcher": {"enabled": true}})
    );
}
