//! The `launcher.*` keys (`docs/start-launcher.md` 9): code defaults, round trip, bad values, `pinned` absent against
//! empty, and the change report.

use serde_json::json;

use super::*;
use crate::{Launcher, WebEngine};

fn at<'a>(v: &'a Value, dotted: &str) -> Option<&'a Value> {
    dotted.split('.').try_fold(v, |v, part| v.get(part))
}

#[test]
fn the_code_defaults_keep_the_launcher_off_and_its_options_on() {
    let l = Settings::default().launcher;
    assert_eq!(
        l,
        Launcher {
            enabled: false,
            win_key: true,
            file_search: true,
            recent_files: true,
            history: true,
            windows: true,
            commands: true,
            web_engine: WebEngine::DuckDuckGo,
            pinned: None,
        }
    );
    // A file without the section (an install from before the launcher) reads the code defaults.
    let p = parse("{}").unwrap();
    assert!(!p.settings.launcher.enabled && p.warnings.is_empty());
    let p = parse(r#"{"dock": {"icon_px": 60}}"#).unwrap();
    assert_eq!(p.settings.launcher, Launcher::default());
}

#[test]
fn the_written_defaults_name_every_key_but_the_absent_pins() {
    let v = to_value(&Settings::default());
    for (key, want) in [
        ("launcher.enabled", false),
        ("launcher.win_key", true),
        ("launcher.file_search", true),
        ("launcher.recent_files", true),
        ("launcher.history", true),
        ("launcher.windows", true),
        ("launcher.commands", true),
    ] {
        assert_eq!(at(&v, key), Some(&json!(want)), "{key}");
    }
    assert_eq!(at(&v, "launcher.web_engine"), Some(&json!("duckduckgo")));
    assert_eq!(at(&v, "launcher.pinned"), None);
}

#[test]
fn every_launcher_key_survives_a_round_trip() {
    let full = vec![
        pin(Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"), None),
        Pin {
            path: Some(r"C:\Program Files\App\app.exe".into()),
            args: Some("--x".into()),
            name: Some("App".into()),
            ..Pin::default()
        },
    ];
    for (pinned, web_engine) in [
        (None, WebEngine::Google),
        (Some(Vec::new()), WebEngine::Bing),
        (Some(full), WebEngine::Brave),
        (None, WebEngine::Startpage),
        (None, WebEngine::DuckDuckGo),
    ] {
        let s = Settings {
            launcher: Launcher {
                enabled: true,
                win_key: false,
                file_search: false,
                recent_files: false,
                history: false,
                windows: false,
                commands: false,
                web_engine,
                pinned,
            },
            ..Settings::default()
        };
        let p = parse(&to_json(&s)).unwrap();
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
        assert_eq!(p.settings, s);
    }
}

#[test]
fn absent_pins_and_an_empty_list_stay_apart() {
    assert_eq!(parse("{}").unwrap().settings.launcher.pinned, None);
    assert_eq!(
        parse(r#"{"launcher": {"enabled": true}}"#)
            .unwrap()
            .settings
            .launcher
            .pinned,
        None
    );
    let empty = parse(r#"{"launcher": {"pinned": []}}"#).unwrap();
    assert_eq!(empty.settings.launcher.pinned, Some(Vec::new()));
    assert!(empty.warnings.is_empty());

    let mut s = Settings::default();
    assert_eq!(at(&to_value(&s), "launcher.pinned"), None);
    s.launcher.pinned = Some(Vec::new());
    assert_eq!(at(&to_value(&s), "launcher.pinned"), Some(&json!([])));
    // The dock's list does not stand in for it.
    s.launcher.pinned = None;
    s.dock.pinned.push(pin(None, Some("a.exe")));
    assert_eq!(parse(&to_json(&s)).unwrap().settings.launcher.pinned, None);
}

#[test]
fn bad_values_fall_back_with_a_warning_each() {
    let p = parse(
        r#"{"launcher": {"enabled": "yes", "win_key": 0,
            "file_search": null, "recent_files": [], "history": {}, "pinned": "none"}}"#,
    )
    .unwrap();
    assert_eq!(p.settings.launcher, Launcher::default());
    assert_eq!(p.warnings.len(), 6, "{:?}", p.warnings);
    for key in [
        "enabled",
        "win_key",
        "file_search",
        "recent_files",
        "history",
        "pinned",
    ] {
        let name = format!("launcher.{key}:");
        assert!(
            p.warnings.iter().any(|w| w.starts_with(&name)),
            "{key}: {:?}",
            p.warnings
        );
    }
    let p = parse(r#"{"launcher": 3}"#).unwrap();
    assert_eq!(p.settings.launcher, Launcher::default());
    assert_eq!(
        p.warnings,
        ["launcher: expected an object, using the defaults"]
    );
}

#[test]
fn the_new_keys_fall_back_with_a_warning_each() {
    // An engine this build does not know (a name from a newer version, a typo, a wrong type) loads as DuckDuckGo.
    for bad in [r#""ecosia""#, r#""Google""#, "3", "null", r#""""#] {
        let p = parse(&format!(
            r#"{{"launcher": {{"web_engine": {bad}, "windows": "no", "commands": 1}}}}"#
        ))
        .unwrap();
        assert_eq!(p.settings.launcher, Launcher::default(), "{bad}");
        assert_eq!(p.warnings.len(), 3, "{bad}: {:?}", p.warnings);
        let engine: Vec<_> = p
            .warnings
            .iter()
            .filter(|w| w.starts_with("launcher.web_engine:"))
            .collect();
        assert_eq!(engine.len(), 1, "{bad}: {:?}", p.warnings);
        assert!(engine[0].contains("duckduckgo, google, bing, brave, startpage"));
    }
    let p = parse(r#"{"launcher": {"web_engine": "startpage", "windows": false}}"#).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert_eq!(p.settings.launcher.web_engine, WebEngine::Startpage);
    assert!(!p.settings.launcher.windows && p.settings.launcher.commands);
}

#[test]
fn a_pin_with_neither_aumid_nor_path_is_dropped_and_the_list_stays_the_users() {
    let p = parse(r#"{"launcher": {"pinned": [{"name": "x"}]}}"#).unwrap();
    assert_eq!(p.settings.launcher.pinned, Some(Vec::new()));
    assert_eq!(p.warnings.len(), 1, "{:?}", p.warnings);
    assert!(
        p.warnings[0].starts_with("launcher.pinned[0]:"),
        "{:?}",
        p.warnings
    );
}

#[test]
fn the_diff_names_each_launcher_key() {
    let change = |f: fn(&mut Settings)| {
        let a = Settings::default();
        let mut b = a.clone();
        f(&mut b);
        changed_keys(&a, &b)
    };
    assert_eq!(change(|s| s.launcher.enabled = true), ["launcher.enabled"]);
    assert_eq!(change(|s| s.launcher.win_key = false), ["launcher.win_key"]);
    assert_eq!(
        change(|s| s.launcher.file_search = false),
        ["launcher.file_search"]
    );
    assert_eq!(
        change(|s| s.launcher.recent_files = false),
        ["launcher.recent_files"]
    );
    assert_eq!(change(|s| s.launcher.history = false), ["launcher.history"]);
    assert_eq!(change(|s| s.launcher.windows = false), ["launcher.windows"]);
    assert_eq!(
        change(|s| s.launcher.commands = false),
        ["launcher.commands"]
    );
    assert_eq!(
        change(|s| s.launcher.web_engine = WebEngine::Brave),
        ["launcher.web_engine"]
    );
    // Absent to empty is a change, and so is the way back; the dock's pins are another key.
    assert_eq!(
        change(|s| s.launcher.pinned = Some(Vec::new())),
        ["launcher.pinned"]
    );
    assert_eq!(
        change(|s| s.launcher.pinned = Some(vec![pin(None, Some("a.exe"))])),
        ["launcher.pinned"]
    );
    let mut with = Settings::default();
    with.launcher.pinned = Some(Vec::new());
    assert_eq!(
        changed_keys(&with, &Settings::default()),
        ["launcher.pinned"]
    );
    let mut empty = Settings::default();
    empty.launcher.pinned = Some(Vec::new());
    let mut full = empty.clone();
    full.launcher.pinned = Some(vec![pin(None, Some("a.exe"))]);
    assert_eq!(changed_keys(&empty, &full), ["launcher.pinned"]);
    assert!(changed_keys(&empty, &empty.clone()).is_empty());
}

#[test]
fn a_launcher_key_is_written_into_the_file_only_when_it_changes() {
    let old = Settings::default();
    let mut new = old.clone();
    new.launcher.enabled = true;
    new.launcher.web_engine = WebEngine::Google;
    new.launcher.commands = false;
    new.launcher.pinned = Some(Vec::new());
    let mut root = Obj::new();
    apply_changes(&mut root, &old, &new, &[]);
    assert_eq!(
        Value::Object(root),
        json!({"launcher": {
            "enabled": true, "commands": false, "web_engine": "google", "pinned": []
        }})
    );
}

#[test]
fn a_file_with_the_retired_in_fullscreen_key_loads_quietly_and_loses_it_at_the_next_write() {
    let text = r#"{"launcher": {"enabled": true, "in_fullscreen": true, "history": false}}"#;
    let p = parse(text).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert!(p.settings.launcher.enabled && !p.settings.launcher.history);
    assert!(!to_json(&p.settings).contains("in_fullscreen\": true"));
    let Ok(Value::Object(mut root)) = serde_json::from_str::<Value>(text) else {
        panic!()
    };
    let mut new = p.settings.clone();
    new.launcher.file_search = false;
    apply_changes(&mut root, &p.settings, &new, &[]);
    assert_eq!(
        Value::Object(root),
        json!({"launcher": {"enabled": true, "history": false, "file_search": false}})
    );
}

#[test]
fn pins_going_back_to_absent_leave_the_file() {
    let mut old = Settings::default();
    old.launcher.pinned = Some(vec![pin(None, Some("a.exe"))]);
    let new = Settings::default();
    let Value::Object(mut root) = json!({
        "launcher": {"enabled": true, "pinned": [{"path": "a.exe"}], "sparkle": 1},
        "extra": 1
    }) else {
        panic!()
    };
    apply_changes(&mut root, &old, &new, &[]);
    assert_eq!(
        Value::Object(root),
        json!({"launcher": {"enabled": true, "sparkle": 1}, "extra": 1})
    );
    // A file that never had the section stays as it is.
    let mut bare = Obj::new();
    apply_changes(&mut bare, &old, &new, &[]);
    assert!(bare.is_empty());
}
