//! The rows of the Launcher page (`docs/start-launcher.md` 9).

use dbb_config::{changed_keys, release_defaults};

use super::*;

const KEYS: [&str; 6] = [
    "launcher.enabled",
    "launcher.win_key",
    "launcher.in_fullscreen",
    "launcher.file_search",
    "launcher.recent_files",
    "launcher.history",
];

#[test]
fn the_launcher_page_has_the_six_rows_in_order_with_their_labels() {
    let rows: Vec<(&str, &str, &str)> = rows_of(Page::Launcher)
        .map(|r| (r.key, r.card, r.label))
        .collect();
    assert_eq!(
        rows,
        [
            (
                "launcher.enabled",
                "Start",
                "Use the dbb launcher instead of Start"
            ),
            ("launcher.win_key", "Start", "Open it with the Windows key"),
            (
                "launcher.in_fullscreen",
                "Start",
                "Also over full-screen games"
            ),
            ("launcher.file_search", "Search", "Search files"),
            ("launcher.recent_files", "Search", "Show recent files"),
            ("launcher.history", "Search", "Learn from what I open"),
        ]
    );
    for r in rows_of(Page::Launcher) {
        assert!(matches!(r.control, Control::Toggle), "{}", r.key);
    }
    assert!(
        row_of("launcher.pinned").is_none(),
        "the pins are managed in the panel"
    );
}

#[test]
fn the_launcher_page_follows_the_dock_in_the_sidebar_and_has_its_arg() {
    assert_eq!(Page::Launcher.index(), Page::Dock.index() + 1);
    assert_eq!(Page::Launcher.title(), "Launcher");
    assert_eq!(Page::from_arg("launcher"), Some(Page::Launcher));
}

#[test]
fn the_rows_say_what_the_spec_says() {
    let hint = |key: &str| row_of(key).unwrap().hint;
    assert_eq!(
        hint("launcher.enabled"),
        "A glass search panel for apps, files, settings and power. Windows' Start stays one click away in its footer."
    );
    let win = hint("launcher.win_key");
    for needle in [
        "Win+E keep working",
        "full-screen games (unless you turn that on below), administrator windows and the lock screen",
        "keyboard hook",
        "one unassigned key (0xE8)",
        "anti-cheat software in a windowed game can see both",
    ] {
        assert!(win.contains(needle), "{needle}: {win}");
    }
    let full = hint("launcher.in_fullscreen");
    for needle in [
        "Off is the default and recommended",
        "takes the focus from it",
        "A keyboard hook keeps running over the game",
        "replaces the release of the Windows key with its own key events",
        "an unassigned key, 0xE8, and a Windows key up",
        "may send a short Alt tap",
        "anti-cheat software can see all of this",
    ] {
        assert!(full.contains(needle), "{needle}: {full}");
    }
    assert_eq!(
        hint("launcher.file_search"),
        "Uses the Windows Search index on this PC; nothing leaves it."
    );
    assert_eq!(
        hint("launcher.recent_files"),
        "Also hidden when Windows does not keep recent items."
    );
    assert_eq!(
        hint("launcher.history"),
        "Kept on this PC. Switching it off deletes what was learned."
    );
}

#[test]
fn the_second_row_is_shut_while_the_first_is_off() {
    let win = row_of("launcher.win_key").unwrap();
    assert_eq!(
        win.gate.map(|g| (g.key, g.name)),
        Some(("launcher.enabled", "true"))
    );
    let mut s = Settings::default();
    assert!(
        !is_enabled(win, &s),
        "the code defaults leave the launcher off"
    );
    assert!(set(&mut s, "launcher.enabled", &Value::Bool(true)));
    assert!(is_enabled(win, &s));
    assert!(set(&mut s, "launcher.enabled", &Value::Bool(false)));
    assert!(!is_enabled(win, &s));
    assert!(
        is_enabled(row_of("launcher.enabled").unwrap(), &s),
        "the switch itself stays usable"
    );
    // The search options do not wait for it.
    for key in &KEYS[3..] {
        assert!(row_of(key).unwrap().gate.is_none(), "{key}");
    }
    // A new install (the release defaults) opens the row.
    assert!(is_enabled(win, &release_defaults()));
}

#[test]
fn the_full_screen_row_is_shut_while_the_windows_key_row_is_off() {
    let full = row_of("launcher.in_fullscreen").unwrap();
    assert_eq!(
        full.gate.map(|g| (g.key, g.name)),
        Some(("launcher.win_key", "true"))
    );
    let mut s = Settings::default();
    assert!(is_enabled(full, &s), "win_key is on by default");
    assert!(set(&mut s, "launcher.win_key", &Value::Bool(false)));
    assert!(!is_enabled(full, &s));
    assert!(set(&mut s, "launcher.win_key", &Value::Bool(true)));
    assert!(is_enabled(full, &s));
    assert!(
        is_enabled(row_of("launcher.win_key").unwrap(), &release_defaults()),
        "the row it follows stays usable"
    );
}

#[test]
fn each_launcher_row_changes_only_its_own_key_and_refuses_a_wrong_kind() {
    let base = Settings::default();
    for key in KEYS {
        let Some(Value::Bool(now)) = get(&base, key) else {
            panic!("{key} has no bool")
        };
        let mut s = base.clone();
        assert!(set(&mut s, key, &Value::Bool(!now)), "{key}");
        assert_eq!(get(&s, key), Some(Value::Bool(!now)), "{key}");
        assert_eq!(changed_keys(&base, &s), [key], "{key}");
        let before = s.clone();
        assert!(!set(&mut s, key, &Value::Num(1.0)), "{key}");
        assert!(!set(&mut s, key, &Value::Name("on".into())), "{key}");
        assert_eq!(s, before, "{key}");
    }
}

#[test]
fn the_rows_read_the_code_defaults_and_leave_the_pins_alone() {
    let s = Settings::default();
    assert_eq!(get(&s, "launcher.enabled"), Some(Value::Bool(false)));
    for key in KEYS[1..].iter().filter(|k| **k != "launcher.in_fullscreen") {
        assert_eq!(get(&s, key), Some(Value::Bool(true)), "{key}");
    }
    assert_eq!(
        get(&s, "launcher.in_fullscreen"),
        Some(Value::Bool(false)),
        "the game rule is off until asked for"
    );
    assert_eq!(get(&s, "launcher.pinned"), None);
    let mut kept = Settings::default();
    kept.launcher.pinned = Some(Vec::new());
    let before = kept.clone();
    for key in KEYS {
        assert!(set(&mut kept, key, &Value::Bool(true)));
    }
    assert_eq!(
        kept.launcher.pinned, before.launcher.pinned,
        "an empty list stays empty"
    );
}
