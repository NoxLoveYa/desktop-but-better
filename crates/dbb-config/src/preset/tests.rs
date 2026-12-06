use super::*;
use crate::preset::testdata::EXAMPLE;
use crate::{DockMonitor, GlassMode, HoverEffect, Monitors, Pin};

fn picked(s: &Settings, keys: &[&str]) -> Vec<Option<Value>> {
    let all: HashMap<String, Value> = flatten(&to_value(s)).into_iter().collect();
    keys.iter().map(|k| all.get(*k).cloned()).collect()
}

fn pin(path: &str) -> Pin {
    Pin {
        path: Some(path.into()),
        ..Pin::default()
    }
}

/// A PC with its own setup: what a preset must never touch.
fn with_local(mut s: Settings) -> Settings {
    s.dock.pinned = vec![pin("C:\\apps\\a.exe"), pin("C:\\apps\\b.exe")];
    s.dock.pins_imported = true;
    s.dock.windows_pins = vec!["w".into()];
    s.dock.unpinned = vec!["u".into()];
    s.dock.enabled = false;
    s.dock.monitor = DockMonitor::All;
    s.top_bar.enabled = false;
    s.top_bar.tray = true;
    s.top_bar.tray_expanded.set("\\\\.\\DISPLAY2", true);
    s.glass.mode = GlassMode::Refraction;
    s.monitors = Monitors::Primary;
    s.start_at_signin = true;
    s
}

/// A look that differs from the defaults in many preset keys.
fn styled() -> Settings {
    let mut s = Settings::default();
    s.glass.appearance = 0.2;
    s.glass.opacity = 0.8;
    s.top_bar.scale = 1.1;
    s.top_bar.window_title = false;
    s.top_bar.background = true;
    s.top_bar.item_background.clock = true;
    s.dock.icon_px = 70;
    s.dock.hover_effect = HoverEffect::Lift;
    s.dock.label = false;
    s.clock.format = "HH:mm".into();
    s.clock.seconds = true;
    s
}

fn local_keys(s: &Settings) -> Vec<Option<Value>> {
    picked(s, LOCAL_KEYS)
}

fn preset_keys(s: &Settings) -> Vec<Option<Value>> {
    picked(s, PRESET_KEYS)
}

#[test]
fn capture_of_the_defaults_is_empty() {
    let p = capture(&Settings::default(), "Plain");
    assert_eq!(p.settings(), &Settings::default());
    let v = to_value_sparse(&p);
    assert_eq!(v["settings"], json!({}));
    assert_eq!(v, json!({"dbb_preset": 1, "name": "Plain", "settings": {}}));
}

#[test]
fn capture_holds_preset_keys_only() {
    let p = capture(&with_local(styled()), "Mine");
    assert_eq!(local_keys(p.settings()), local_keys(&Settings::default()));
    assert_eq!(preset_keys(p.settings()), preset_keys(&styled()));
}

#[test]
fn capture_then_apply_gives_back_the_preset_keys_and_leaves_the_rest() {
    let p = capture(&with_local(styled()), "Mine");
    let mut target = with_local(Settings::default());
    target.dock.pinned = vec![pin("C:\\other.exe")];
    target.start_at_signin = false;
    target.monitors = Monitors::All;
    let out = apply(&target, &p);
    assert_eq!(preset_keys(&out), preset_keys(&styled()));
    assert_eq!(local_keys(&out), local_keys(&target));
    assert_eq!(out.dock.pinned, vec![pin("C:\\other.exe")]);
    assert_eq!(out.monitors, Monitors::All);
    assert!(!out.start_at_signin);
    assert_eq!(out.glass.mode, GlassMode::Refraction);
    assert!(out.top_bar.tray && !out.top_bar.enabled);
}

#[test]
fn apply_sets_the_default_where_the_preset_lists_nothing() {
    let current = with_local(styled());
    let out = apply(&current, &capture(&Settings::default(), "Default"));
    assert_eq!(preset_keys(&out), preset_keys(&Settings::default()));
    assert_eq!(local_keys(&out), local_keys(&current));
}

#[test]
fn apply_is_idempotent() {
    let p = capture(&styled(), "x");
    let once = apply(&with_local(Settings::default()), &p);
    assert_eq!(apply(&once, &p), once);
}

#[test]
fn diff_names_the_keys_that_change_in_table_order() {
    let current = Settings::default();
    let p = capture(&styled(), "x");
    let keys: Vec<String> = diff(&current, &p).into_iter().map(|c| c.key).collect();
    assert_eq!(
        keys,
        [
            "glass.appearance",
            "glass.opacity",
            "top_bar.scale",
            "top_bar.window_title",
            "top_bar.background",
            "top_bar.item_background.clock",
            "dock.icon_px",
            "dock.hover_effect",
            "dock.label",
            "clock.format",
            "clock.seconds",
        ]
    );
    let c = &diff(&current, &p)[6];
    assert_eq!((c.from.clone(), c.to.clone()), (json!(56), json!(70)));
    let hover = diff(&current, &p)
        .into_iter()
        .find(|c| c.key == "dock.hover_effect");
    assert_eq!(hover.unwrap().to, json!("lift"));
}

#[test]
fn diff_ignores_keys_that_are_not_preset_keys() {
    let p = capture(&Settings::default(), "x");
    assert!(diff(&with_local(Settings::default()), &p).is_empty());
    assert!(matches(&with_local(Settings::default()), &p));
}

#[test]
fn matches_follows_the_diff() {
    let p = capture(&styled(), "x");
    assert!(!matches(&Settings::default(), &p));
    assert!(matches(&with_local(styled()), &p));
    assert!(matches(&apply(&Settings::default(), &p), &p));
    let mut near = styled();
    near.dock.icon_px = 71;
    assert!(!matches(&near, &p));
}

#[test]
fn the_file_text_is_sparse_and_pretty() {
    let p = capture(&with_local(styled()), "Evening");
    let text = to_json(&p);
    assert!(text.ends_with("}\n") && text.contains("\n  \"dbb_preset\": 1"));
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["name"], "Evening");
    assert_eq!(
        v["settings"]["dock"],
        json!({"icon_px": 70, "hover_effect": "lift", "label": false})
    );
    assert_eq!(
        v["settings"]["glass"],
        json!({"appearance": 0.2, "opacity": 0.8})
    );
    assert!(
        v["settings"].get("monitors").is_none() && v["settings"]["dock"].get("pinned").is_none()
    );
    assert!(!text.contains("evil") && !text.contains("C:\\\\apps"));
}

#[test]
fn text_and_file_round_trip() {
    let p = capture(&with_local(styled()), "Evening");
    let clip = export(&p);
    assert!(clip.starts_with(codec::PREFIX));
    assert!(clip[codec::PREFIX.len()..]
        .chars()
        .all(|c| matches!(c, 'a'..='z' | '2'..='7')));
    let a = import(&clip).unwrap();
    assert_eq!(a.preset, p);
    assert!(a.notes.is_empty());
    assert_eq!(import_json(&to_json(&p)).unwrap().preset, p);
}

#[test]
fn the_example_applies() {
    let imported = import(EXAMPLE).unwrap();
    let out = apply(&with_local(styled()), &imported.preset);
    assert_eq!(out.glass.appearance, 0.0);
    assert_eq!(out.glass.edge_dark, 0.35);
    assert!(out.top_bar.background);
    assert_eq!(out.top_bar.background_opacity, 40);
    // Not listed: the default, not what was there.
    assert_eq!(out.dock.icon_px, Settings::default().dock.icon_px);
    assert_eq!(out.dock.pinned, with_local(styled()).dock.pinned);
    assert!(export(&imported.preset).len() > codec::PREFIX.len());
}

#[test]
fn capture_cleans_the_name() {
    assert_eq!(capture(&Settings::default(), " A\u{202e}b\n ").name, "Ab");
    assert_eq!(capture(&Settings::default(), "\u{202e}").name, "Preset");
}

#[test]
fn applying_through_update_writes_only_the_changed_keys_once() {
    let dir = std::env::temp_dir().join(format!("dbb-preset-update-{}", std::process::id()));
    let path = dir.join("settings.json");
    let _ = std::fs::remove_dir_all(&dir);
    crate::atomic_write(
        &path,
        "{\"sparkle\": 1, \"dock\": {\"pinned\": [{\"path\": \"C:\\\\a.exe\"}], \"icon_px\": 60}}",
    )
    .unwrap();
    let p = capture(&styled(), "x");
    let out = crate::update(&path, |s| *s = apply(s, &p)).unwrap();
    assert_eq!(out.dock.icon_px, 70);
    assert_eq!(out.dock.pinned.len(), 1);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("sparkle") && text.contains("a.exe") && text.contains("\"lift\""));
    let _ = std::fs::remove_dir_all(&dir);
}
