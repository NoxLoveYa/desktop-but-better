//! The keys of the audio items (`docs/audio-items.md` 8): defaults, round trip, bad values, the change report and the
//! write of the lists.

use serde_json::json;

use super::*;
use crate::{release_defaults, MICROPHONE_IGNORE_DEFAULT};

/// Every audio key with its default, as the dotted key and the JSON value of `to_value`.
fn defaults() -> Vec<(&'static str, Value)> {
    vec![
        ("top_bar.volume_apps", json!(true)),
        ("top_bar.volume_switch", json!(true)),
        ("top_bar.volume_hidden", json!([])),
        ("top_bar.microphone", json!(true)),
        ("top_bar.microphone_show", json!("active")),
        ("top_bar.microphone_hotkey", json!("")),
        ("top_bar.microphone_hidden", json!([])),
        ("top_bar.microphone_ignore", json!(["nvcontainer.exe"])),
        ("top_bar.item_background.microphone", json!(false)),
    ]
}

/// Every audio key with a value that is not the default, and its JSON text.
fn changed() -> Vec<(&'static str, &'static str)> {
    vec![
        ("top_bar.volume_apps", "false"),
        ("top_bar.volume_switch", "false"),
        ("top_bar.volume_hidden", r#"["{0.0.0.00000000}.{a}"]"#),
        ("top_bar.microphone", "false"),
        ("top_bar.microphone_show", r#""always""#),
        ("top_bar.microphone_hotkey", r#""Ctrl+Alt+M""#),
        ("top_bar.microphone_hidden", r#"["{0.0.1.00000000}.{b}"]"#),
        ("top_bar.microphone_ignore", r#"["better-mic.exe"]"#),
        ("top_bar.item_background.microphone", "true"),
    ]
}

/// A file with only `key: json` (the key nested the way the file nests it).
fn file_with(key: &str, json: &str) -> String {
    match key.split('.').collect::<Vec<_>>().as_slice() {
        [section, leaf] => format!(r#"{{"{section}": {{"{leaf}": {json}}}}}"#),
        [section, sub, leaf] => format!(r#"{{"{section}": {{"{sub}": {{"{leaf}": {json}}}}}}}"#),
        other => panic!("{other:?}"),
    }
}

fn at<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(v, |v, part| v.get(part))
}

#[test]
fn every_audio_key_is_written_with_its_default() {
    let file = to_value(&Settings::default());
    for (key, want) in defaults() {
        assert_eq!(at(&file, key), Some(&want), "{key}");
    }
    let d = Settings::default().top_bar;
    assert_eq!(d.microphone_show, MicShow::Active);
    assert!(d.volume_apps && d.volume_switch && d.microphone && !d.item_background.microphone);
}

#[test]
fn a_file_without_the_audio_keys_reads_the_defaults_without_warnings() {
    let p = parse(r#"{"top_bar": {"volume": false}, "dock": {"icon_px": 60}}"#).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let t = p.settings.top_bar;
    let d = TopBar::default();
    assert_eq!(
        (
            t.volume_apps,
            t.volume_switch,
            t.microphone,
            t.microphone_show
        ),
        (
            d.volume_apps,
            d.volume_switch,
            d.microphone,
            d.microphone_show
        )
    );
    assert_eq!(
        (t.microphone_hotkey, t.volume_hidden, t.microphone_hidden),
        (String::new(), Vec::<String>::new(), Vec::<String>::new())
    );
    assert_eq!(t.microphone_ignore, ["nvcontainer.exe"]);
}

#[test]
fn every_audio_key_reads_writes_and_reports_its_change() {
    for (key, text) in changed() {
        let p = parse(&file_with(key, text)).unwrap();
        assert!(p.warnings.is_empty(), "{key}: {:?}", p.warnings);
        let written = to_value(&p.settings);
        assert_eq!(
            at(&written, key),
            Some(&serde_json::from_str::<Value>(text).unwrap()),
            "{key}"
        );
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
    }
}

#[test]
fn a_bad_audio_value_takes_the_default_and_warns_under_its_key() {
    let bad = [
        ("top_bar.volume_apps", r#""yes""#),
        ("top_bar.volume_switch", "1"),
        ("top_bar.volume_hidden", "true"),
        ("top_bar.microphone", r#""on""#),
        ("top_bar.microphone_show", r#""sometimes""#),
        ("top_bar.microphone_show", "3"),
        ("top_bar.microphone_hotkey", r#""Ctrl+Nope""#),
        ("top_bar.microphone_hotkey", "42"),
        ("top_bar.microphone_hidden", r#""x""#),
        ("top_bar.microphone_ignore", "7"),
        ("top_bar.item_background.microphone", r#""yes""#),
    ];
    for (key, text) in bad {
        let p = parse(&file_with(key, text)).unwrap();
        assert_eq!(p.settings, Settings::default(), "{key} = {text}");
        assert!(
            p.warnings.iter().any(|w| w.starts_with(&format!("{key}:"))),
            "{key} = {text}: {:?}",
            p.warnings
        );
    }
}

#[test]
fn the_ignore_list_defaults_to_nvcontainer_and_an_empty_list_is_a_choice() {
    assert_eq!(MICROPHONE_IGNORE_DEFAULT, ["nvcontainer.exe"]);
    assert_eq!(
        Settings::default().top_bar.microphone_ignore,
        MICROPHONE_IGNORE_DEFAULT
    );
    let none = parse(&file_with("top_bar.microphone_ignore", "[]")).unwrap();
    assert!(none.settings.top_bar.microphone_ignore.is_empty() && none.warnings.is_empty());
    assert_eq!(
        parse(&to_json(&none.settings)).unwrap().settings,
        none.settings,
        "the empty list survives the file"
    );
    assert_eq!(
        changed_keys(&Settings::default(), &none.settings),
        ["top_bar.microphone_ignore"]
    );
}

#[test]
fn the_ignore_list_is_lower_case_trimmed_and_without_duplicates() {
    let p = parse(&file_with(
        "top_bar.microphone_ignore",
        r#"["Better-Mic.EXE", " better-mic.exe ", "", 5, "obs64.exe"]"#,
    ))
    .unwrap();
    assert_eq!(
        p.settings.top_bar.microphone_ignore,
        ["better-mic.exe", "obs64.exe"]
    );
}

#[test]
fn the_shortcut_is_kept_as_typed_but_trimmed_and_empty_means_none() {
    for (text, want) in [
        (r#""Pause""#, "Pause"),
        (r#""  ctrl+alt+m ""#, "ctrl+alt+m"),
        (r#""F24""#, "F24"),
        (r#""""#, ""),
    ] {
        let p = parse(&file_with("top_bar.microphone_hotkey", text)).unwrap();
        assert_eq!(p.settings.top_bar.microphone_hotkey, want, "{text}");
        assert!(p.warnings.is_empty(), "{text}: {:?}", p.warnings);
    }
}

#[test]
fn the_lists_are_written_only_when_they_change() {
    let mut root = Obj::new();
    let old = Settings::default();
    let mut new = old.clone();
    new.top_bar.microphone_hidden = vec!["{0.0.1.00000000}.{b}".into()];
    apply_changes(&mut root, &old, &new, &[]);
    assert_eq!(
        Value::Object(root.clone()),
        json!({"top_bar": {"microphone_hidden": ["{0.0.1.00000000}.{b}"]}})
    );
    // Back to the default: the key stays in the file with the default value, no other key is added.
    apply_changes(&mut root, &new, &old, &[]);
    assert_eq!(
        Value::Object(root),
        json!({"top_bar": {"microphone_hidden": []}})
    );
}

#[test]
fn the_release_defaults_state_the_microphone_item_and_its_show_mode() {
    let t = release_defaults().top_bar;
    assert!(t.microphone && t.microphone_show == MicShow::Active);
    assert!(t.volume_apps && t.volume_switch && t.microphone_hotkey.is_empty());
    assert_eq!(t.microphone_ignore, MICROPHONE_IGNORE_DEFAULT);
}
