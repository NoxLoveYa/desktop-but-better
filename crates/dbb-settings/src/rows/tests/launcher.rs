//! The rows of the Launcher page (`docs/start-launcher.md` 9).

use dbb_config::{changed_keys, release_defaults, WebEngine};

use super::*;

/// The switches of the page (every row but the engine choice).
const KEYS: [&str; 7] = [
    "launcher.enabled",
    "launcher.win_key",
    "launcher.file_search",
    "launcher.recent_files",
    "launcher.history",
    "launcher.windows",
    "launcher.commands",
];

#[test]
fn the_launcher_page_has_its_rows_in_order_with_their_labels() {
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
            ("launcher.file_search", "Search", "Search files"),
            ("launcher.recent_files", "Search", "Show recent files"),
            ("launcher.history", "Search", "Learn from what I open"),
            ("launcher.windows", "Search", "Search open windows"),
            ("launcher.commands", "Commands", "Commands"),
            ("launcher.web_engine", "Commands", "Web search engine"),
        ]
    );
    for r in rows_of(Page::Launcher) {
        let engine = r.key == "launcher.web_engine";
        assert_eq!(matches!(r.control, Control::Choice(_)), engine, "{}", r.key);
        assert_eq!(matches!(r.control, Control::Toggle), !engine, "{}", r.key);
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
        "Win+Space opens the launcher too, so it no longer switches the keyboard layout (except over administrator windows or with Sticky Keys on)",
        "It also works over full-screen games",
        "administrator windows and the lock screen",
        "keyboard hook",
        "one unassigned key (0xE8)",
    ] {
        assert!(win.contains(needle), "{needle}: {win}");
    }
    assert!(!win.contains("anti-cheat"), "no anti-cheat warning: {win}");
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
        "Kept on this PC, with the command lines you run. Switching it off deletes what was learned."
    );
    assert_eq!(
        hint("launcher.windows"),
        "Find a window by its title or its app, and switch to it."
    );
    assert_eq!(
        hint("launcher.commands"),
        "Type > to run a command line, kill to end a program, ? to search the web in your browser, = to calculate. dbb itself sends nothing over the network."
    );
}

#[test]
fn the_engine_row_offers_the_five_engines_and_is_shut_while_commands_are_off() {
    let row = row_of("launcher.web_engine").unwrap();
    let Control::Choice(opts) = row.control else {
        panic!("a choice")
    };
    assert_eq!(
        opts.iter().map(|o| (o.name, o.label)).collect::<Vec<_>>(),
        [
            ("duckduckgo", "DuckDuckGo"),
            ("google", "Google"),
            ("bing", "Bing"),
            ("brave", "Brave Search"),
            ("startpage", "Startpage"),
        ]
    );
    assert!(opts.iter().all(|o| o.note.is_none()));
    assert_eq!(
        row.gate.map(|g| (g.key, g.name)),
        Some(("launcher.commands", "true"))
    );
    let mut s = Settings::default();
    assert!(is_enabled(row, &s), "commands are on by default");
    assert!(set(&mut s, "launcher.commands", &Value::Bool(false)));
    assert!(!is_enabled(row, &s));
    assert!(is_enabled(row_of("launcher.commands").unwrap(), &s));
    assert!(is_enabled(row, &release_defaults()));
    // A shut row keeps its value.
    assert_eq!(get(&s, row.key), Some(Value::Name("duckduckgo".into())));
}

#[test]
fn the_engine_row_reads_writes_and_refuses_like_a_choice() {
    let base = Settings::default();
    assert_eq!(
        get(&base, "launcher.web_engine"),
        Some(Value::Name("duckduckgo".into()))
    );
    for (name, engine) in [
        ("google", WebEngine::Google),
        ("bing", WebEngine::Bing),
        ("brave", WebEngine::Brave),
        ("startpage", WebEngine::Startpage),
    ] {
        let mut s = base.clone();
        assert!(set(
            &mut s,
            "launcher.web_engine",
            &Value::Name(name.into())
        ));
        assert_eq!(s.launcher.web_engine, engine);
        assert_eq!(changed_keys(&base, &s), ["launcher.web_engine"]);
    }
    let mut s = base.clone();
    for bad in [
        Value::Name("ecosia".into()),
        Value::Name("Google".into()),
        Value::Bool(true),
        Value::Num(1.0),
    ] {
        assert!(!set(&mut s, "launcher.web_engine", &bad), "{bad:?}");
    }
    assert_eq!(s, base);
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
    // The search options and the command switches do not wait for it.
    for key in &KEYS[2..] {
        assert!(row_of(key).unwrap().gate.is_none(), "{key}");
    }
    // A new install (the release defaults) opens the row.
    assert!(is_enabled(win, &release_defaults()));
}

#[test]
fn the_full_screen_setting_is_gone() {
    let key = ["launcher", "in_fullscreen"].join(".");
    assert!(row_of(&key).is_none());
    assert_eq!(get(&Settings::default(), &key), None);
    let mut s = Settings::default();
    assert!(!set(&mut s, &key, &Value::Bool(true)));
    assert_eq!(s, Settings::default());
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
    for key in &KEYS[1..] {
        assert_eq!(get(&s, key), Some(Value::Bool(true)), "{key}");
    }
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
