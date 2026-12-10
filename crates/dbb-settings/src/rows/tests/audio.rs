//! The rows of the audio items (`docs/audio-items.md` 8): the Sound and Microphone cards of the Top bar page.

use dbb_config::{changed_keys, hotkey, release_defaults, MicShow, MICROPHONE_IGNORE_DEFAULT};

use super::*;

/// Every audio row: key, card, label.
const AUDIO_ROWS: [(&str, &str, &str); 6] = [
    (
        "top_bar.item_background.microphone",
        "Backgrounds",
        "Microphone",
    ),
    ("top_bar.microphone", "Items", "Microphone"),
    ("top_bar.volume_apps", "Sound", "Apps in the sound popover"),
    (
        "top_bar.volume_switch",
        "Sound",
        "Switch the output from the popover",
    ),
    (
        "top_bar.microphone_show",
        "Microphone",
        "Show the microphone icon",
    ),
    ("top_bar.microphone_hotkey", "Microphone", "Mute shortcut"),
];

/// The audio keys that have no row: the popovers write them.
const NO_ROW: [&str; 3] = [
    "top_bar.volume_hidden",
    "top_bar.microphone_hidden",
    "top_bar.microphone_ignore",
];

#[test]
fn the_audio_rows_are_on_the_top_bar_page_in_their_cards() {
    for (key, card, label) in AUDIO_ROWS {
        let r = row_of(key).unwrap_or_else(|| panic!("{key} has no row"));
        assert_eq!(
            (r.page, r.card, r.label),
            (Page::TopBar, card, label),
            "{key}"
        );
    }
    for key in NO_ROW {
        assert!(row_of(key).is_none(), "{key}");
        assert_eq!(get(&Settings::default(), key), None, "{key}");
        let mut s = Settings::default();
        assert!(!set(&mut s, key, &Value::Bool(true)), "{key}");
        assert_eq!(s, Settings::default(), "{key}");
    }
}

#[test]
fn the_controls_are_toggles_a_choice_and_a_text_with_ready_made_shortcuts() {
    for key in [
        "top_bar.microphone",
        "top_bar.volume_apps",
        "top_bar.volume_switch",
        "top_bar.item_background.microphone",
    ] {
        assert!(
            matches!(row_of(key).unwrap().control, Control::Toggle),
            "{key}"
        );
    }
    let Control::Choice(opts) = row_of("top_bar.microphone_show").unwrap().control else {
        panic!("a choice")
    };
    assert_eq!(
        opts.iter().map(|o| (o.name, o.label)).collect::<Vec<_>>(),
        [("active", "While in use or muted"), ("always", "Always")]
    );
    let Control::Text { presets } = row_of("top_bar.microphone_hotkey").unwrap().control else {
        panic!("a text")
    };
    assert_eq!(
        presets.iter().map(|p| p.0).collect::<Vec<_>>(),
        ["", "Pause", "ScrollLock", "F13", "Ctrl+Alt+M"]
    );
    for (value, _) in presets {
        assert!(hotkey::is_valid(value), "{value:?}");
    }
}

#[test]
fn the_hints_carry_the_warnings_of_the_spec() {
    assert_eq!(
        row_of("top_bar.volume_switch").unwrap().hint,
        "Uses an undocumented part of Windows; turn off if switching misbehaves."
    );
    assert!(row_of("top_bar.microphone_hotkey")
        .unwrap()
        .hint
        .ends_with("If nothing happens, another program uses this shortcut."));
}

#[test]
fn the_microphone_rows_are_shut_while_the_microphone_item_is_off() {
    let mut s = Settings::default();
    for key in ["top_bar.microphone_show", "top_bar.microphone_hotkey"] {
        let r = row_of(key).unwrap();
        assert_eq!(
            r.gate.map(|g| (g.key, g.name)),
            Some(("top_bar.microphone", "true")),
            "{key}"
        );
        assert!(is_enabled(r, &s), "{key}: the item is on by default");
    }
    assert!(set(&mut s, "top_bar.microphone", &Value::Bool(false)));
    for key in ["top_bar.microphone_show", "top_bar.microphone_hotkey"] {
        assert!(!is_enabled(row_of(key).unwrap(), &s), "{key}");
    }
    assert!(
        is_enabled(row_of("top_bar.microphone").unwrap(), &s),
        "the switch itself stays usable"
    );
    assert!(is_enabled(
        row_of("top_bar.item_background.microphone").unwrap(),
        &s
    ));
}

#[test]
fn the_apps_row_is_shut_while_the_volume_item_is_off() {
    let mut s = Settings::default();
    let r = row_of("top_bar.volume_apps").unwrap();
    assert_eq!(
        r.gate.map(|g| (g.key, g.name)),
        Some(("top_bar.volume", "true"))
    );
    assert!(is_enabled(r, &s));
    assert!(set(&mut s, "top_bar.volume", &Value::Bool(false)));
    assert!(!is_enabled(r, &s));
}

/// The kill switch covers the output switch and the microphone's input switch: either item opens it.
#[test]
fn the_switch_row_is_usable_while_the_volume_or_the_microphone_item_is_on() {
    let r = row_of("top_bar.volume_switch").unwrap();
    let mut s = Settings::default();
    assert!(is_enabled(r, &s));
    assert!(set(&mut s, "top_bar.volume", &Value::Bool(false)));
    assert!(is_enabled(r, &s), "the microphone item is still on");
    assert!(set(&mut s, "top_bar.microphone", &Value::Bool(false)));
    assert!(!is_enabled(r, &s), "both items are off");
    assert!(set(&mut s, "top_bar.volume", &Value::Bool(true)));
    assert!(is_enabled(r, &s), "the volume item is on again");
}

#[test]
fn the_toggles_read_the_defaults_and_change_only_their_own_key() {
    let base = Settings::default();
    let want = [
        ("top_bar.volume_apps", true),
        ("top_bar.volume_switch", true),
        ("top_bar.microphone", true),
        ("top_bar.item_background.microphone", false),
    ];
    for (key, now) in want {
        assert_eq!(get(&base, key), Some(Value::Bool(now)), "{key}");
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
fn the_show_mode_reads_and_writes_its_two_names_and_refuses_others() {
    let mut s = Settings::default();
    assert_eq!(
        get(&s, "top_bar.microphone_show"),
        Some(Value::Name("active".into()))
    );
    assert!(set(
        &mut s,
        "top_bar.microphone_show",
        &Value::Name("always".into())
    ));
    assert_eq!(s.top_bar.microphone_show, MicShow::Always);
    assert_eq!(
        changed_keys(&Settings::default(), &s),
        ["top_bar.microphone_show"]
    );
    for bad in [
        Value::Name("sometimes".into()),
        Value::Name("Always".into()),
        Value::Bool(true),
    ] {
        assert!(!set(&mut s, "top_bar.microphone_show", &bad), "{bad:?}");
    }
    assert_eq!(s.top_bar.microphone_show, MicShow::Always);
    assert!(set(
        &mut s,
        "top_bar.microphone_show",
        &Value::Name("active".into())
    ));
    assert_eq!(s, Settings::default());
}

#[test]
fn the_shortcut_accepts_a_good_text_trimmed_and_empty_and_refuses_junk() {
    let mut s = Settings::default();
    assert_eq!(
        get(&s, "top_bar.microphone_hotkey"),
        Some(Value::Name(String::new()))
    );
    for (typed, kept) in [
        ("Ctrl+Alt+M", "Ctrl+Alt+M"),
        ("  f13 ", "f13"),
        ("Win+Shift+Pause", "Win+Shift+Pause"),
        ("", ""),
    ] {
        assert!(
            set(
                &mut s,
                "top_bar.microphone_hotkey",
                &Value::Name(typed.into())
            ),
            "{typed:?}"
        );
        assert_eq!(
            get(&s, "top_bar.microphone_hotkey"),
            Some(Value::Name(kept.into())),
            "{typed:?}"
        );
    }
    assert!(set(
        &mut s,
        "top_bar.microphone_hotkey",
        &Value::Name("Pause".into())
    ));
    for junk in [
        Value::Name("Ctrl+".into()),
        Value::Name("Ctrl+Ctrl+M".into()),
        Value::Name("F25".into()),
        Value::Name("M".into()),
        Value::Name("Home".into()),
        Value::Name("hello".into()),
        Value::Bool(true),
        Value::Num(13.0),
    ] {
        assert!(!set(&mut s, "top_bar.microphone_hotkey", &junk), "{junk:?}");
    }
    assert_eq!(
        s.top_bar.microphone_hotkey, "Pause",
        "a refused value changes nothing"
    );
}

#[test]
fn the_lists_of_the_popovers_survive_every_row() {
    let mut s = Settings::default();
    s.top_bar.volume_hidden = vec!["a".into()];
    s.top_bar.microphone_hidden = vec!["b".into()];
    s.top_bar.microphone_ignore = Vec::new();
    let before = s.clone();
    for (key, _, _) in AUDIO_ROWS {
        let r = row_of(key).unwrap();
        let v = match r.control {
            Control::Toggle => Value::Bool(true),
            Control::Choice(opts) => Value::Name(opts[0].name.into()),
            _ => Value::Name("Pause".into()),
        };
        assert!(set(&mut s, key, &v), "{key}");
    }
    assert_eq!(
        (
            &s.top_bar.volume_hidden,
            &s.top_bar.microphone_hidden,
            &s.top_bar.microphone_ignore
        ),
        (
            &before.top_bar.volume_hidden,
            &before.top_bar.microphone_hidden,
            &before.top_bar.microphone_ignore
        )
    );
}

#[test]
fn the_ignore_default_of_the_config_is_the_one_of_the_microphone_service() {
    assert_eq!(
        MICROPHONE_IGNORE_DEFAULT,
        dbb_win::audio::mic::DEFAULT_IGNORE
    );
    assert_eq!(
        Settings::default().top_bar.microphone_ignore,
        dbb_win::audio::mic::DEFAULT_IGNORE
    );
}

#[test]
fn a_reset_gives_the_release_defaults_of_the_microphone() {
    let mut s = Settings::default();
    assert!(set(&mut s, "top_bar.microphone", &Value::Bool(false)));
    assert!(set(
        &mut s,
        "top_bar.microphone_show",
        &Value::Name("always".into())
    ));
    crate::model::reset(&mut s);
    let release = release_defaults();
    assert_eq!(
        get(&s, "top_bar.microphone"),
        get(&release, "top_bar.microphone")
    );
    assert_eq!(s.top_bar.microphone_show, MicShow::Active);
    assert!(s.top_bar.microphone);
}
