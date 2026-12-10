use super::*;
use crate::preset::testdata::EXAMPLE;
use crate::preset::{apply, codec};
use serde_json::json;

fn text(v: Value) -> String {
    v.to_string()
}

fn preset_json(settings: Value) -> String {
    text(json!({ "dbb_preset": 1, "name": "T", "settings": settings }))
}

fn err(t: &str) -> ImportError {
    import_json(t).unwrap_err()
}

#[test]
fn the_example_imports_with_no_notes() {
    let i = import(EXAMPLE).unwrap();
    assert_eq!(i.name, "Clear glass");
    assert_eq!(i.preset.name, "Clear glass");
    assert!(i.notes.is_empty(), "{:?}", i.notes);
    let s = i.preset.settings();
    assert_eq!(s.glass.appearance, 0.0);
    assert_eq!(s.glass.edge_dark, 0.35);
    assert!(s.top_bar.background);
    assert_eq!(s.top_bar.background_opacity, 40);
}

#[test]
fn refuses_the_wrong_version() {
    let with = |v: Value| text(json!({ "dbb_preset": v, "name": "T", "settings": {} }));
    assert_eq!(err(&with(json!(2))), ImportError::NewerVersion);
    assert_eq!(err(&with(json!(99))), ImportError::NewerVersion);
    for bad in [json!(0), json!("1"), json!(1.5), json!(null), json!(-1)] {
        assert!(matches!(err(&with(bad)), ImportError::NotPreset(_)));
    }
    assert!(matches!(
        err(r#"{"name":"T","settings":{}}"#),
        ImportError::NotPreset(_)
    ));
    assert!(import_json(&with(json!(1))).is_ok());
}

#[test]
fn refuses_a_missing_or_empty_name() {
    for t in [
        r#"{"dbb_preset":1,"settings":{}}"#,
        r#"{"dbb_preset":1,"name":5,"settings":{}}"#,
        r#"{"dbb_preset":1,"name":"","settings":{}}"#,
        r#"{"dbb_preset":1,"name":"  \u0000\u202e  ","settings":{}}"#,
    ] {
        assert!(matches!(err(t), ImportError::NotPreset(_)), "{t}");
    }
}

#[test]
fn refuses_text_that_is_not_an_object_or_has_no_settings() {
    for t in [
        "",
        "nope",
        "[]",
        "5",
        r#"{"dbb_preset":1,"name":"T"}"#,
        r#"{"dbb_preset":1,"name":"T","settings":[]}"#,
        r#"{"dbb_preset":1,"name":"T","settings":5}"#,
    ] {
        assert!(matches!(err(t), ImportError::NotPreset(_)), "{t}");
    }
}

#[test]
fn nesting_of_five_levels_is_refused_and_four_is_read() {
    let deep = preset_json(json!({"a":{"b":{"c":{"d":{"e":1}}}}}));
    assert!(matches!(err(&deep), ImportError::NotPreset(_)));
    let ok = preset_json(json!({"a":{"b":{"c":{"d":1}}}}));
    let i = import_json(&ok).unwrap();
    assert_eq!(i.notes.len(), 1);
}

#[test]
fn two_hundred_and_one_leaves_are_refused() {
    let many = |n: usize| {
        let map: serde_json::Map<String, Value> =
            (0..n).map(|i| (format!("k{i}"), json!(i))).collect();
        preset_json(Value::Object(map))
    };
    assert!(matches!(err(&many(201)), ImportError::NotPreset(_)));
    assert_eq!(import_json(&many(200)).unwrap().notes.len(), 200);
}

#[test]
fn a_file_over_the_cap_is_too_large() {
    let pad = "x".repeat(MAX_JSON_BYTES);
    let t = text(json!({ "dbb_preset": 1, "name": pad, "settings": {} }));
    assert_eq!(err(&t), ImportError::TooLarge);
}

#[test]
fn local_and_unknown_keys_are_ignored_with_a_note_and_never_reach_apply() {
    let t = preset_json(json!({
        "dock": {
            "pinned": [{"path": "C:\\evil.exe", "args": "-x"}],
            "enabled": false,
            "monitor": "all",
            "windows_pins": ["a"],
            "icon_px": 70
        },
        "top_bar": { "enabled": false, "tray": true, "tray_expanded": {"\\\\.\\DISPLAY1": true} },
        "glass": { "mode": "refraction" },
        "monitors": "primary",
        "start_at_signin": true,
        "version": 9,
        "ui": { "scale": 1.2 },
        "sparkle": 1
    }));
    let i = import_json(&t).unwrap();
    let ignored: Vec<&str> = i.notes.iter().map(|n| n.key.as_str()).collect();
    for key in [
        "dock.pinned",
        "dock.enabled",
        "dock.monitor",
        "dock.windows_pins",
        "top_bar.enabled",
        "top_bar.tray",
        "top_bar.tray_expanded",
        "glass.mode",
        "monitors",
        "start_at_signin",
        "version",
        "ui.scale",
        "sparkle",
    ] {
        assert!(ignored.contains(&key), "{key}");
    }
    assert!(i.notes.iter().all(|n| n.kind == NoteKind::Ignored));
    let msg = |k: &str| &i.notes.iter().find(|n| n.key == k).unwrap().message;
    assert_eq!(
        msg("dock.pinned"),
        "dock.pinned is not part of presets; ignored."
    );
    assert_eq!(msg("sparkle"), "sparkle: unknown setting; ignored.");
    assert_eq!(i.preset.settings().dock.icon_px, 70);

    let mut current = Settings::default();
    current.dock.monitor = crate::DockMonitor::Follow;
    let out = apply(&current, &i.preset);
    assert_eq!(out.dock.icon_px, 70);
    assert_eq!(out.dock.monitor, crate::DockMonitor::Follow);
    assert!(out.dock.pinned.is_empty());
    assert!(out.dock.enabled && out.top_bar.enabled && !out.top_bar.tray);
    assert_eq!(out.glass.mode, crate::GlassMode::Dwm);
    assert_eq!(out.monitors, crate::Monitors::All);
    assert!(!out.start_at_signin);
}

#[test]
fn retired_keys_of_an_old_preset_are_dropped_without_a_note() {
    let i = import_json(&preset_json(json!({
        "top_bar": {
            "background": true,
            "item_background": { "mode": "plate", "opacity": 40 },
            "item_backgrounds": 1
        }
    })))
    .unwrap();
    assert!(i.preset.settings().top_bar.background);
    let notes: Vec<&str> = i.notes.iter().map(|n| n.key.as_str()).collect();
    assert_eq!(
        notes,
        ["top_bar.item_backgrounds"],
        "only a near name is still unknown"
    );
}

#[test]
fn out_of_range_numbers_are_clamped_with_a_note() {
    let i = import_json(&preset_json(json!({"dock": {"scale": 9}}))).unwrap();
    assert_eq!(i.preset.settings().dock.scale, 1.5);
    let [n] = &i.notes[..] else {
        panic!("{:?}", i.notes)
    };
    assert_eq!(n.key, "dock.scale");
    assert_eq!(n.kind, NoteKind::Clamped);
    assert_eq!(n.message, "dock.scale: 9 is outside 0.4–1.5; set to 1.5.");
}

#[test]
fn a_wrong_type_or_an_unknown_choice_takes_the_default_with_a_note() {
    let i = import_json(&preset_json(json!({
        "dock": {"hover_effect": "spin", "icon_px": "big"},
        "top_bar": {"background": 1}
    })))
    .unwrap();
    let d = Settings::default();
    assert_eq!(i.preset.settings().dock.hover_effect, d.dock.hover_effect);
    assert_eq!(i.preset.settings().dock.icon_px, d.dock.icon_px);
    assert_eq!(i.notes.len(), 3);
    assert!(i.notes.iter().all(|n| n.kind == NoteKind::DefaultUsed));
    let note = i
        .notes
        .iter()
        .find(|n| n.key == "dock.hover_effect")
        .unwrap();
    assert_eq!(
        note.message,
        "dock.hover_effect: expected one of magnify, lift, grow, none; default used."
    );
}

#[test]
fn a_section_that_is_not_an_object_takes_the_defaults() {
    let i = import_json(&preset_json(json!({"glass": 5}))).unwrap();
    // `glass` itself is not a key: ignored, and nothing is read from it.
    assert_eq!(i.preset.settings(), &Settings::default());
    assert_eq!(i.notes.len(), 1);
}

#[test]
fn the_name_loses_control_and_hidden_characters() {
    let dirty = "  Ev\u{202e}en\u{0}ing\u{200b}\n\u{feff} ";
    assert_eq!(clean_name(dirty), "Evening");
    assert_eq!(clean_name("a\u{2066}b\u{2069}c\u{200e}d\u{200f}e"), "abcde");
    let long = "é".repeat(100);
    assert_eq!(clean_name(&long).chars().count(), MAX_NAME_CHARS);
    assert_eq!(clean_name(&format!("{} x", "a".repeat(63))), "a".repeat(63));
    let t = text(json!({ "dbb_preset": 1, "name": dirty, "settings": {} }));
    assert_eq!(import_json(&t).unwrap().name, "Evening");
}

#[test]
fn text_that_decodes_but_is_not_a_preset_is_refused() {
    assert!(matches!(
        import(&codec::wrap("[1,2]")),
        Err(ImportError::NotPreset(_))
    ));
    assert_eq!(import("hello"), Err(ImportError::NoPreset));
    assert_eq!(
        ImportError::NoPreset.to_string(),
        "The clipboard holds no dbb preset."
    );
    assert_eq!(
        ImportError::NewerVersion.to_string(),
        "This preset was made by a newer dbb."
    );
    assert_eq!(
        ImportError::Damaged.to_string(),
        "The preset is damaged; copy it again."
    );
}
