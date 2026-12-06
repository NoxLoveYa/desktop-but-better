use super::*;
use crate::preset::tree::flatten;
use crate::preset::{export, import, import_json, is_preset_key, to_json, ImportError};
use crate::{to_value, Settings};
use serde_json::Value;

fn leaves(s: &Settings) -> Vec<(String, Value)> {
    flatten(&to_value(s))
}

/// Numbers compare as numbers (`0` and `0.0` are different JSON values).
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-6,
        _ => a == b,
    }
}

#[test]
fn three_built_ins_in_order() {
    let names: Vec<String> = all().into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["Default", "Clear glass", "Minimal"]);
    assert!(is_builtin_name(" clear GLASS ") && is_builtin_name("minimal"));
    assert!(!is_builtin_name("Evening"));
}

#[test]
fn each_built_in_imports_with_no_notes() {
    for (name, json) in sources() {
        let i = import_json(json).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(&i.name, name);
        assert!(i.notes.is_empty(), "{name}: {:?}", i.notes);
    }
}

#[test]
fn each_built_in_lists_only_preset_keys_and_keeps_every_one_the_settings_know() {
    let defaults = leaves(&Settings::default());
    for (name, json) in sources() {
        let raw: Value = serde_json::from_str(json).unwrap();
        let imported = leaves(import_json(json).unwrap().preset.settings());
        for (key, value) in flatten(&raw["settings"]) {
            assert!(is_preset_key(&key), "{name}: {key}");
            // A key of part 1 reads back once the settings have it.
            if defaults.iter().any(|(k, _)| *k == key) {
                let got = &imported.iter().find(|(k, _)| *k == key).unwrap().1;
                assert!(same(got, &value), "{name}: {key} is {got}, not {value}");
            }
        }
    }
}

#[test]
fn default_is_the_release_defaults_and_the_others_differ_from_the_code_defaults() {
    let defaults = leaves(&Settings::default());
    let release = leaves(&crate::release_defaults());
    let default = &all()[0];
    assert_eq!(default.name, "Default");
    // Every preset key is the release value; every other key stays at the code default.
    for (key, value) in leaves(default.settings()) {
        let source = if is_preset_key(&key) {
            &release
        } else {
            &defaults
        };
        let want = &source.iter().find(|(k, _)| *k == key).unwrap().1;
        assert!(same(&value, want), "{key} is {value}, not {want}");
    }
    assert_ne!(leaves(default.settings()), defaults);
    assert!(default.settings().dock.start_button && default.settings().top_bar.background);
    let minimal = &all()[2];
    assert_ne!(leaves(minimal.settings()), defaults);
    assert!(!minimal.settings().top_bar.window_title);
    assert!(!minimal.settings().dock.label);
}

#[test]
fn each_json_built_in_is_the_release_defaults_with_only_its_listed_keys_set() {
    let release = leaves(&crate::release_defaults());
    let presets = all();
    for (name, json) in sources() {
        let raw: Value = serde_json::from_str(json).unwrap();
        let listed = flatten(&raw["settings"]);
        let preset = presets.iter().find(|p| p.name == *name).unwrap();
        for (key, got) in leaves(preset.settings()) {
            if !is_preset_key(&key) {
                continue;
            }
            let want = match listed.iter().find(|(k, _)| *k == key) {
                Some((_, v)) => v,
                None => &release.iter().find(|(k, _)| *k == key).unwrap().1,
            };
            assert!(same(&got, want), "{name}: {key} is {got}, not {want}");
        }
    }
    // The owner's dock scale is kept, not reset to the code default.
    assert_eq!(
        presets[1].settings().dock.scale,
        crate::release_defaults().dock.scale
    );
}

#[test]
fn each_built_in_round_trips_through_text_and_file() {
    for p in all() {
        let from_clip = import(&export(&p)).unwrap();
        assert_eq!(from_clip.preset, p, "{}", p.name);
        assert!(from_clip.notes.is_empty());
        let from_file = import_json(&to_json(&p)).unwrap();
        assert_eq!(from_file.preset, p, "{}", p.name);
    }
}

#[test]
fn a_damaged_copy_of_a_built_in_is_refused() {
    let text = export(&all()[1]);
    assert_eq!(import(&text[..text.len() - 3]), Err(ImportError::Damaged));
}
