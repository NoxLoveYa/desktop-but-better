use super::*;
use crate::{HoverEffect, Pin};
use std::sync::atomic::{AtomicU32, Ordering};

/// A fresh folder under the system temp dir, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "dbb-config-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("sub").join("settings.json")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn missing_file_loads_the_defaults() {
    let s = Scratch::new();
    let p = load(&s.file()).unwrap();
    assert_eq!(p.settings, Settings::default());
    assert!(p.warnings.is_empty());
}

#[test]
fn atomic_write_creates_the_folder_replaces_the_file_and_leaves_no_temp() {
    let s = Scratch::new();
    let path = s.file();
    atomic_write(&path, "one").unwrap();
    atomic_write(&path, "two").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
    assert_eq!(names(path.parent().unwrap()), ["settings.json"]);
}

#[test]
fn failed_write_leaves_the_old_file_and_no_temp() {
    let s = Scratch::new();
    let path = s.file();
    atomic_write(&path, "old").unwrap();
    // A directory in the place of the target makes the rename fail.
    let blocked = path.parent().unwrap().join("blocked");
    std::fs::create_dir(&blocked).unwrap();
    assert!(atomic_write(&blocked, "new").is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
    assert_eq!(names(path.parent().unwrap()), ["blocked", "settings.json"]);
}

#[test]
fn update_creates_the_file_and_round_trips() {
    let s = Scratch::new();
    let path = s.file();
    let out = update(&path, |c| {
        c.dock.hover_effect = HoverEffect::None;
        c.dock.pinned.push(Pin {
            path: Some("a.exe".into()),
            ..Pin::default()
        });
    })
    .unwrap();
    assert_eq!(out.dock.hover_effect, HoverEffect::None);
    assert_eq!(load(&path).unwrap().settings, out);
    assert_eq!(names(path.parent().unwrap()), ["settings.json"]);
}

#[test]
fn update_changes_one_key_and_keeps_the_rest_including_unknown_keys() {
    let s = Scratch::new();
    let path = s.file();
    atomic_write(&path, r#"{"future": [1, 2], "dock": {"icon_px": 70, "sparkle": true}, "glass": {"scheme": "dark"}}"#).unwrap();
    let out = update(&path, |c| c.dock.label = false).unwrap();
    assert_eq!(out.dock.icon_px, 70);
    assert!(!out.dock.label);
    let text = std::fs::read_to_string(&path).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["future"], serde_json::json!([1, 2]));
    assert_eq!(v["dock"]["sparkle"], true);
    assert_eq!(v["dock"]["icon_px"], 70);
    assert_eq!(v["dock"]["label"], false);
    assert_eq!(v["glass"]["scheme"], "dark");
}

#[test]
fn update_with_no_change_does_not_rewrite() {
    let s = Scratch::new();
    let path = s.file();
    update(&path, |c| c.dock.label = false).unwrap();
    let first = std::fs::metadata(&path).unwrap().modified().unwrap();
    // Same text: the file must not be replaced (a replace would give it a new modified time).
    update(&path, |_| {}).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), first);
}

#[test]
fn update_with_nothing_to_say_creates_no_file() {
    let s = Scratch::new();
    let path = s.file();
    let out = update(&path, |_| {}).unwrap();
    assert_eq!(out, Settings::default());
    assert!(!path.exists());
    // Setting a key to the value it already has (its default) is nothing either.
    update(&path, |c| c.dock.icon_px = 56).unwrap();
    assert!(!path.exists());
}

/// The settings hygiene rule: a write holds the keys that changed, plus what the file already held. No default is
/// written just because the program ran.
#[test]
fn update_writes_only_the_changed_keys() {
    let s = Scratch::new();
    let path = s.file();
    update(&path, |c| {
        c.dock.pinned.push(Pin {
            path: Some("a.exe".into()),
            ..Pin::default()
        })
    })
    .unwrap();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"dock": {"pinned": [{"path": "a.exe"}]}})
    );

    // A second key joins; the first stays; the sections the program never touched do not appear.
    update(&path, |c| c.top_bar.scale = 0.9).unwrap();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"dock": {"pinned": [{"path": "a.exe"}]}, "top_bar": {"scale": 0.9}})
    );

    // A key the file holds at its default stays; a key that goes back to its default is written, not removed.
    atomic_write(&path, r#"{"dock": {"icon_px": 56}}"#).unwrap();
    update(&path, |c| c.dock.label = false).unwrap();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"dock": {"icon_px": 56, "label": false}})
    );
    update(&path, |c| c.dock.label = true).unwrap();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"dock": {"icon_px": 56, "label": true}})
    );
}

#[test]
fn update_replaces_a_section_that_is_not_an_object() {
    let s = Scratch::new();
    let path = s.file();
    atomic_write(&path, r#"{"dock": 5, "extra": true}"#).unwrap();
    update(&path, |c| c.dock.label = false).unwrap();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"dock": {"label": false}, "extra": true})
    );
}

/// A file with the old `ui.scale` keeps it (ignored for the dock); the migration reaches the top bar only.
#[test]
fn update_keeps_the_legacy_ui_scale_in_the_file() {
    let s = Scratch::new();
    let path = s.file();
    atomic_write(&path, r#"{"ui": {"scale": 1.0}}"#).unwrap();
    let out = update(&path, |c| c.dock.label = false).unwrap();
    assert_eq!((out.top_bar.scale, out.dock.scale), (1.0, 0.6));
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"ui": {"scale": 1.0}, "dock": {"label": false}})
    );
}

#[test]
fn update_refuses_to_overwrite_a_broken_file() {
    let s = Scratch::new();
    let path = s.file();
    atomic_write(&path, "{ \"dock\": ").unwrap();
    assert!(matches!(
        update(&path, |c| c.dock.label = false),
        Err(Error::Json(_))
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ \"dock\": ");
    atomic_write(&path, "[1]").unwrap();
    assert!(matches!(update(&path, |_| {}), Err(Error::NotObject)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[1]");
}

#[test]
fn update_normalises_a_value_the_caller_set_out_of_range() {
    let s = Scratch::new();
    let out = update(&s.file(), |c| c.dock.icon_px = 5000).unwrap();
    assert_eq!(out.dock.icon_px, 112);
}

#[test]
fn reload_reports_the_changed_keys_and_keeps_current_on_error() {
    let s = Scratch::new();
    let path = s.file();
    let mut current = Settings::default();
    // Missing file: defaults, nothing changed.
    assert!(reload(&path, &mut current).unwrap().is_empty());

    atomic_write(
        &path,
        r#"{"dock": {"icon_px": 64}, "start_at_signin": true}"#,
    )
    .unwrap();
    assert_eq!(
        reload(&path, &mut current).unwrap(),
        ["dock.icon_px", "start_at_signin"]
    );
    assert_eq!(current.dock.icon_px, 64);
    // Same content again (a notification for another file in the folder): nothing.
    assert!(reload(&path, &mut current).unwrap().is_empty());

    atomic_write(&path, r#"{"dock": {"icon_px": 6"#).unwrap();
    assert!(reload(&path, &mut current).is_err());
    assert_eq!(current.dock.icon_px, 64);
}
