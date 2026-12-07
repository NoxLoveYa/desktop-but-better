//! The rows of the media item, the setting presets and the window switcher.

use dbb_config::{changed_keys, AccentColor};

use super::*;

/// Every new row: key, page, card, label.
const NEW_ROWS: [(&str, Page, &str, &str); 26] = [
    (
        "apps.admin_windows",
        Page::General,
        "Admin windows",
        "Control admin windows (such as Task Manager)",
    ),
    (
        "switcher.enabled",
        Page::General,
        "Alt+Tab",
        "Use the dbb window switcher for Alt+Tab",
    ),
    (
        "switcher.in_fullscreen",
        Page::General,
        "Alt+Tab",
        "Also over full-screen games",
    ),
    ("glass.blur", Page::Appearance, "Glass", "Blur"),
    ("glass.refraction", Page::Appearance, "Glass", "Lens"),
    ("accent.color", Page::Appearance, "Accent", "Accent colour"),
    (
        "accent.highlights",
        Page::Appearance,
        "Accent",
        "Accent highlights",
    ),
    (
        "motion.animations",
        Page::Appearance,
        "Motion",
        "Animations",
    ),
    ("motion.speed", Page::Appearance, "Motion", "Speed"),
    ("top_bar.media", Page::TopBar, "Items", "Media"),
    (
        "top_bar.media_artist",
        Page::TopBar,
        "Items",
        "Media: artist",
    ),
    ("top_bar.media_cover", Page::TopBar, "Items", "Media: cover"),
    (
        "top_bar.media_volume",
        Page::TopBar,
        "Items",
        "Media: volume",
    ),
    (
        "top_bar.item_background.media",
        Page::TopBar,
        "Backgrounds",
        "Media",
    ),
    ("clock.date_format", Page::TopBar, "Clock", "Date"),
    ("dock.corner_radius", Page::Dock, "Dock", "Corner roundness"),
    ("dock.gap_px", Page::Dock, "Dock", "Gap between icons"),
    ("dock.padding_px", Page::Dock, "Dock", "Side padding"),
    (
        "dock.bottom_gap_px",
        Page::Dock,
        "Dock",
        "Distance from the edge",
    ),
    ("dock.reveal_zone_px", Page::Dock, "Dock", "Reveal zone"),
    (
        "dock.magnify_spread",
        Page::Dock,
        "Icons",
        "Magnification spread",
    ),
    ("dock.bounce", Page::Dock, "Icons", "Bounce on launch"),
    ("dock.indicator_style", Page::Dock, "Indicators", "Style"),
    ("dock.indicator_color", Page::Dock, "Indicators", "Colour"),
    (
        "dock.multi_window_click",
        Page::Dock,
        "Clicks",
        "Clicking an app with several windows",
    ),
    (
        "dock.hover_previews",
        Page::Dock,
        "Icons",
        "Window previews on hover",
    ),
];

#[test]
fn every_new_key_has_a_row_with_its_page_card_and_label() {
    for (key, page, card, label) in NEW_ROWS {
        let r = row_of(key).unwrap_or_else(|| panic!("{key} has no row"));
        assert_eq!((r.page, r.card, r.label), (page, card, label), "{key}");
    }
}

/// A value that differs from the default of each new key, in the form the row writes.
fn samples() -> Vec<(&'static str, Value)> {
    let name = |n: &str| Value::Name(n.into());
    vec![
        ("top_bar.media", Value::Bool(false)),
        ("top_bar.media_artist", Value::Bool(false)),
        ("top_bar.media_cover", Value::Bool(false)),
        ("top_bar.media_volume", Value::Bool(false)),
        ("top_bar.item_background.media", Value::Bool(true)),
        ("glass.blur", Value::Num(1.5)),
        ("glass.refraction", Value::Num(0.5)),
        ("dock.corner_radius", Value::Num(0.5)),
        ("dock.indicator_style", name("dot")),
        ("dock.indicator_color", name("accent")),
        ("dock.magnify_spread", Value::Num(3.5)),
        ("dock.bounce", Value::Bool(false)),
        ("dock.multi_window_click", name("recent")),
        ("dock.hover_previews", Value::Bool(false)),
        ("dock.gap_px", Value::Num(12.0)),
        ("dock.padding_px", Value::Num(20.0)),
        ("dock.bottom_gap_px", Value::Num(10.0)),
        ("dock.reveal_zone_px", Value::Num(16.0)),
        ("clock.date_format", name("d MMM")),
        ("motion.animations", Value::Bool(false)),
        ("motion.speed", Value::Num(1.5)),
        ("accent.color", name("#ff8800")),
        ("accent.highlights", Value::Bool(true)),
        ("switcher.enabled", Value::Bool(true)),
        ("switcher.in_fullscreen", Value::Bool(true)),
        ("apps.admin_windows", Value::Bool(true)),
    ]
}

#[test]
fn a_new_row_changes_only_its_own_key() {
    let base = Settings::default();
    for (key, v) in samples() {
        let mut s = base.clone();
        assert!(set(&mut s, key, &v), "{key}: {v:?} refused");
        assert_eq!(changed_keys(&base, &s), [key], "{key}");
        assert_eq!(get(&s, key), Some(v), "{key}");
    }
}

#[test]
fn the_defaults_of_the_new_keys_are_todays_behaviour() {
    let s = Settings::default();
    let name = |n: &str| Some(Value::Name(n.into()));
    for (key, want) in [
        ("top_bar.media", Some(Value::Bool(true))),
        ("top_bar.media_artist", Some(Value::Bool(true))),
        ("top_bar.media_cover", Some(Value::Bool(true))),
        ("top_bar.media_volume", Some(Value::Bool(true))),
        ("top_bar.item_background.media", Some(Value::Bool(false))),
        ("glass.blur", Some(Value::Num(1.0))),
        ("glass.refraction", Some(Value::Num(1.0))),
        ("dock.corner_radius", Some(Value::Num(0.375))),
        ("dock.indicator_style", name("bar")),
        ("dock.indicator_color", name("ink")),
        ("dock.magnify_spread", Some(Value::Num(2.5))),
        ("dock.bounce", Some(Value::Bool(true))),
        ("dock.multi_window_click", name("list")),
        ("dock.hover_previews", Some(Value::Bool(true))),
        ("dock.gap_px", Some(Value::Num(8.0))),
        ("dock.padding_px", Some(Value::Num(18.0))),
        ("dock.bottom_gap_px", Some(Value::Num(6.0))),
        ("dock.reveal_zone_px", Some(Value::Num(8.0))),
        ("clock.date_format", name("ddd d MMM")),
        ("motion.animations", Some(Value::Bool(true))),
        ("motion.speed", Some(Value::Num(1.0))),
        ("accent.color", name("default")),
        ("accent.highlights", Some(Value::Bool(false))),
        ("switcher.enabled", Some(Value::Bool(false))),
        ("switcher.in_fullscreen", Some(Value::Bool(false))),
        ("apps.admin_windows", Some(Value::Bool(false))),
    ] {
        assert_eq!(get(&s, key), want, "{key}");
    }
}

#[test]
fn the_new_sliders_hold_the_config_ranges_and_clamp() {
    for (key, num, decimals, unit, ends, integer) in [
        (
            "glass.blur",
            range::GLASS_BLUR,
            2,
            "\u{d7}",
            Some(("None", "Strong")),
            false,
        ),
        (
            "glass.refraction",
            range::GLASS_REFRACTION,
            2,
            "\u{d7}",
            Some(("Flat", "Strong")),
            false,
        ),
        (
            "motion.speed",
            range::MOTION_SPEED,
            2,
            "\u{d7}",
            Some(("Slow", "Fast")),
            false,
        ),
        (
            "dock.corner_radius",
            range::DOCK_CORNER_RADIUS,
            2,
            "",
            Some(("Rounded", "Pill")),
            false,
        ),
        (
            "dock.magnify_spread",
            range::DOCK_MAGNIFY_SPREAD,
            1,
            " icons",
            Some(("Narrow", "Wide")),
            false,
        ),
        ("dock.gap_px", range::DOCK_GAP_PX, 0, " px", None, true),
        (
            "dock.padding_px",
            range::DOCK_PADDING_PX,
            0,
            " px",
            None,
            true,
        ),
        (
            "dock.bottom_gap_px",
            range::DOCK_BOTTOM_GAP_PX,
            0,
            " px",
            None,
            true,
        ),
        (
            "dock.reveal_zone_px",
            range::DOCK_REVEAL_ZONE_PX,
            0,
            " px",
            None,
            true,
        ),
    ] {
        let Control::Slider {
            num: n,
            integer: i,
            unit: u,
            decimals: d,
            ends: e,
        } = row_of(key).unwrap().control
        else {
            panic!("{key} is a slider")
        };
        assert_eq!(
            (n.min, n.max, n.default),
            (num.min, num.max, num.default),
            "{key}"
        );
        assert_eq!((i, u, d, e), (integer, unit, decimals, ends), "{key}");
        let mut s = Settings::default();
        assert!(set(&mut s, key, &Value::Num(1e6)), "{key}");
        assert_eq!(get(&s, key), Some(Value::Num(num.max)), "{key}");
        assert!(set(&mut s, key, &Value::Num(-1e6)), "{key}");
        assert_eq!(get(&s, key), Some(Value::Num(num.min)), "{key}");
        assert!(!set(&mut s, key, &Value::Bool(true)), "{key}: a wrong kind");
    }
}

#[test]
fn the_new_choices_offer_every_name_with_its_label() {
    let labels = |key: &str| {
        let Control::Choice(opts) = row_of(key).unwrap().control else {
            panic!("{key} is a choice")
        };
        opts.iter().map(|o| (o.name, o.label)).collect::<Vec<_>>()
    };
    assert_eq!(
        labels("dock.indicator_style"),
        [("bar", "Bar"), ("dot", "Dot"), ("none", "None")]
    );
    assert_eq!(
        labels("dock.indicator_color"),
        [("ink", "Text colour"), ("accent", "Accent")]
    );
    assert_eq!(
        labels("dock.multi_window_click"),
        [
            ("list", "Shows its windows"),
            ("recent", "Brings the last one forward")
        ]
    );
    let mut s = Settings::default();
    for key in [
        "dock.indicator_style",
        "dock.indicator_color",
        "dock.multi_window_click",
    ] {
        assert!(!set(&mut s, key, &Value::Name("spin".into())), "{key}");
        assert!(!set(&mut s, key, &Value::Bool(true)), "{key}");
    }
    assert_eq!(s, Settings::default());
}

#[test]
fn rows_wait_for_the_switch_they_depend_on() {
    let gated = [
        (
            "glass.refraction",
            "glass.mode",
            Value::Name("refraction".into()),
        ),
        ("motion.speed", "motion.animations", Value::Bool(false)),
        ("top_bar.media_artist", "top_bar.media", Value::Bool(false)),
        ("top_bar.media_cover", "top_bar.media", Value::Bool(false)),
        ("top_bar.media_volume", "top_bar.media", Value::Bool(false)),
        (
            "switcher.in_fullscreen",
            "switcher.enabled",
            Value::Bool(true),
        ),
        (
            "dock.magnify_spread",
            "dock.hover_effect",
            Value::Name("lift".into()),
        ),
        (
            "dock.reveal_zone_px",
            "dock.space",
            Value::Name("autohide".into()),
        ),
    ];
    for (key, switch, flipped) in gated {
        let row = row_of(key).unwrap();
        let mut s = Settings::default();
        let open_by_default = is_enabled(row, &s);
        assert!(set(&mut s, switch, &flipped), "{switch}");
        assert_ne!(
            is_enabled(row, &s),
            open_by_default,
            "{key} follows {switch}"
        );
        assert!(
            is_enabled(row_of(switch).unwrap(), &s),
            "{switch} itself stays usable"
        );
    }
    // The switcher's second row is shut by default, the lens row until refraction is chosen.
    let s = Settings::default();
    assert!(!is_enabled(row_of("switcher.in_fullscreen").unwrap(), &s));
    assert!(!is_enabled(row_of("glass.refraction").unwrap(), &s));
    assert!(is_enabled(row_of("motion.speed").unwrap(), &s));
}

#[test]
fn the_switcher_rows_say_it_is_experimental_and_off_in_fullscreen_games() {
    let on = row_of("switcher.enabled").unwrap();
    assert!(matches!(on.control, Control::Toggle));
    assert!(on.hint.starts_with("Experimental"), "{}", on.hint);
    assert!(on.hint.contains("keyboard hook"), "{}", on.hint);
    assert!(on.hint.contains("full-screen games"), "{}", on.hint);
    let full = row_of("switcher.in_fullscreen").unwrap();
    assert!(matches!(full.control, Control::Toggle));
    assert!(
        full.hint.contains("full-screen app (a game)"),
        "{}",
        full.hint
    );
    assert!(full.hint.contains("default"), "{}", full.hint);
    assert!(
        full.hint
            .contains("one unassigned key press (0xE8) per Alt+Tab"),
        "{}",
        full.hint
    );
    assert!(
        full.hint.contains(
            "A dock click or window-list pick brings its window over a game whatever this says"
        ),
        "{}",
        full.hint
    );
    assert!(
        full.hint.contains("anti-cheat sees both") && full.hint.contains("not recommended"),
        "{}",
        full.hint
    );
}

#[test]
fn the_admin_windows_row_is_a_toggle_that_says_why_and_what_the_helper_does() {
    let r = row_of("apps.admin_windows").unwrap();
    assert!(matches!(r.control, Control::Toggle));
    assert!(r.gate.is_none(), "it needs no other switch");
    for needle in [
        "Task Manager",
        "administrator",
        "approval",
        "only brings those windows to the front",
        "a short Alt key tap",
        "minimises and restores them",
        "ends when dbb ends",
    ] {
        assert!(r.hint.contains(needle), "{needle}: {}", r.hint);
    }
    let mut s = Settings::default();
    assert!(!set(
        &mut s,
        "apps.admin_windows",
        &Value::Name("on".into())
    ));
    assert!(!set(&mut s, "apps.admin_windows", &Value::Num(1.0)));
    assert_eq!(s, Settings::default());
}

#[test]
fn the_accent_color_row_takes_the_three_forms_and_refuses_the_rest() {
    let r = row_of("accent.color").unwrap();
    let Control::Text { presets } = r.control else {
        panic!("a text row")
    };
    assert_eq!(
        presets,
        [("default", "dbb blue"), ("system", "Windows accent")]
    );
    let mut s = Settings::default();
    assert!(set(
        &mut s,
        "accent.color",
        &Value::Name(" #FF8800 ".into())
    ));
    assert_eq!(s.accent.color, AccentColor::Rgb([0xff, 0x88, 0x00]));
    assert_eq!(
        get(&s, "accent.color"),
        Some(Value::Name("#ff8800".into())),
        "read back in lower case"
    );
    assert!(set(&mut s, "accent.color", &Value::Name("system".into())));
    assert_eq!(s.accent.color, AccentColor::System);
    let before = s.clone();
    for bad in ["", "red", "#fff", "#gg0000", "ff8800"] {
        assert!(
            !set(&mut s, "accent.color", &Value::Name(bad.into())),
            "{bad:?}"
        );
    }
    assert!(!set(&mut s, "accent.color", &Value::Bool(true)));
    assert_eq!(s, before);
}

#[test]
fn the_date_row_offers_the_pictures_and_refuses_bad_ones() {
    let Control::Text { presets } = row_of("clock.date_format").unwrap().control else {
        panic!("a text row")
    };
    assert_eq!(
        presets,
        [
            ("ddd d MMM", "Fri 4 Dec"),
            ("dddd d MMMM", "Friday 4 December"),
            ("d MMM", "4 Dec"),
            ("ddd", "Fri"),
            ("none", "No date"),
        ]
    );
    let mut s = Settings::default();
    assert!(set(
        &mut s,
        "clock.date_format",
        &Value::Name("  dddd d MMMM ".into())
    ));
    assert_eq!(s.clock.date_format, "dddd d MMMM");
    assert!(set(
        &mut s,
        "clock.date_format",
        &Value::Name("none".into())
    ));
    assert_eq!(s.clock.date_format, "none");
    let before = s.clone();
    for bad in [
        "",
        "   ",
        "123456789012345678901234567890123",
        "d\tMMM",
        "d\nMMM",
    ] {
        assert!(
            !set(&mut s, "clock.date_format", &Value::Name(bad.into())),
            "{bad:?}"
        );
    }
    assert!(!set(&mut s, "clock.date_format", &Value::Num(1.0)));
    assert_eq!(s, before);
}

#[test]
fn the_dock_page_keeps_its_cards_together_and_the_new_card_follows_icons() {
    let mut cards: Vec<&str> = Vec::new();
    for r in rows_of(Page::Dock) {
        if cards.last() != Some(&r.card) {
            cards.push(r.card);
        }
    }
    assert_eq!(
        cards,
        ["Dock", "Icons", "Indicators", "Name label", "Clicks"]
    );
    let mut cards: Vec<&str> = Vec::new();
    for r in rows_of(Page::Appearance) {
        if cards.last() != Some(&r.card) {
            cards.push(r.card);
        }
    }
    assert_eq!(cards, ["Glass", "Size", "Accent", "Motion"]);
}
