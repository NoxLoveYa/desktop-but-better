use super::*;
use dbb_config::{
    range, to_value, CornerAction, DockMonitor, DockSpace, GlassMode, HoverEffect, IndicatorColor,
    IndicatorStyle, KeyboardLabel, LabelStyle, LabelWeight, MicShow, Monitors, MultiWindowClick,
    Scheme, StatsStyle, WebEngine,
};

mod audio;
mod extras;
mod fps;
mod keys;
mod launcher;
mod status;

/// True when the dotted key (`dock.icon_px`) is in the settings JSON.
fn in_json(v: &serde_json::Value, key: &str) -> bool {
    key.split('.').try_fold(v, |v, part| v.get(part)).is_some()
}

/// The names a choice key accepts, from the enum itself.
fn names_of(key: &str) -> &'static [&'static str] {
    match key {
        "monitors" => Monitors::NAMES,
        "glass.mode" => GlassMode::NAMES,
        "glass.scheme" => Scheme::NAMES,
        "dock.space" => DockSpace::NAMES,
        "dock.monitor" => DockMonitor::NAMES,
        "dock.hover_effect" => HoverEffect::NAMES,
        "dock.label_weight" => LabelWeight::NAMES,
        "dock.label_style" => LabelStyle::NAMES,
        "dock.indicator_style" => IndicatorStyle::NAMES,
        "dock.indicator_color" => IndicatorColor::NAMES,
        "dock.multi_window_click" => MultiWindowClick::NAMES,
        "hot_corners.top_left"
        | "hot_corners.top_right"
        | "hot_corners.bottom_left"
        | "hot_corners.bottom_right" => CornerAction::NAMES,
        "top_bar.keyboard_label" => KeyboardLabel::NAMES,
        "top_bar.stats_style" => StatsStyle::NAMES,
        "top_bar.microphone_show" => MicShow::NAMES,
        "launcher.web_engine" => WebEngine::NAMES,
        other => panic!("no choice enum for {other}"),
    }
}

#[test]
fn keys_are_unique_and_every_key_is_in_the_settings_file() {
    let file = to_value(&Settings::default());
    let mut seen = std::collections::HashSet::new();
    for r in ROWS {
        assert!(seen.insert(r.key), "{} twice", r.key);
        assert!(
            in_json(&file, r.key),
            "{} is not a key of settings.json",
            r.key
        );
        assert!(
            get(&Settings::default(), r.key).is_some(),
            "{} has no getter",
            r.key
        );
    }
}

#[test]
fn pages_with_rows_and_pages_drawn_by_hand() {
    for p in [
        Page::General,
        Page::Appearance,
        Page::TopBar,
        Page::Dock,
        Page::Launcher,
    ] {
        assert!(rows_of(p).next().is_some(), "{p:?}");
    }
    for p in [Page::Presets, Page::Pinned, Page::Advanced, Page::About] {
        assert!(rows_of(p).next().is_none(), "{p:?}");
    }
    // Rows of one card are next to each other, so the window can draw card after card.
    for p in Page::ALL {
        let mut closed: Vec<&str> = Vec::new();
        let mut last = "";
        for r in rows_of(p) {
            if r.card != last {
                assert!(!closed.contains(&r.card), "{p:?}: card {} is split", r.card);
                if !last.is_empty() {
                    closed.push(last);
                }
                last = r.card;
            }
        }
    }
}

#[test]
fn choice_options_are_exactly_the_names_the_config_accepts() {
    for r in ROWS {
        if let Control::Choice(opts) = r.control {
            let got: Vec<&str> = opts.iter().map(|o| o.name).collect();
            assert_eq!(got, names_of(r.key), "{}", r.key);
        }
    }
}

#[test]
fn the_glass_row_offers_refraction_as_a_usable_choice() {
    let Control::Choice(opts) = row_of("glass.mode").unwrap().control else {
        panic!("glass.mode is a choice")
    };
    let refraction = opts
        .iter()
        .find(|o| o.name == "refraction")
        .expect("a refraction option");
    assert!(
        refraction.note.is_none(),
        "refraction is no longer marked as coming later"
    );
    let mut s = Settings::default();
    assert_eq!(
        get(&s, "glass.mode"),
        Some(Value::Name("dwm".into())),
        "option B stays the default"
    );
    assert!(set(&mut s, "glass.mode", &Value::Name("refraction".into())));
    assert_eq!(s.glass.mode, GlassMode::Refraction);
}

#[test]
fn the_space_row_offers_all_three_modes_as_usable_choices() {
    let Control::Choice(opts) = row_of("dock.space").unwrap().control else {
        panic!("dock.space is a choice")
    };
    assert_eq!(
        opts.iter().map(|o| o.name).collect::<Vec<_>>(),
        ["reserve", "overlay", "autohide"]
    );
    assert!(
        opts.iter().all(|o| o.note.is_none()),
        "overlay and autohide no longer wait for a later release"
    );
    let mut s = Settings::default();
    assert_eq!(
        get(&s, "dock.space"),
        Some(Value::Name("reserve".into())),
        "the strip is reserved by default"
    );
    for (name, space) in [
        ("overlay", DockSpace::Overlay),
        ("autohide", DockSpace::Autohide),
        ("reserve", DockSpace::Reserve),
    ] {
        assert!(set(&mut s, "dock.space", &Value::Name(name.into())));
        assert_eq!(s.dock.space, space);
        assert_eq!(get(&s, "dock.space"), Some(Value::Name(name.into())));
    }
}

#[test]
fn slider_ranges_are_the_config_ranges_and_hold_the_default() {
    let d = Settings::default();
    for r in ROWS {
        if let Control::Slider { num, .. } = r.control {
            assert!(
                num.min < num.max && (num.min..=num.max).contains(&num.default),
                "{}",
                r.key
            );
            let Some(Value::Num(now)) = get(&d, r.key) else {
                panic!("{} is not a number", r.key)
            };
            assert!(
                (now - num.default).abs() < 1e-6,
                "{}: default {now} vs {}",
                r.key,
                num.default
            );
        }
    }
    // The ones written by hand in the table are the ones of dbb-config.
    let Control::Slider { num, .. } = row_of("dock.icon_px").unwrap().control else {
        panic!()
    };
    assert_eq!(
        (num.min, num.max),
        (range::DOCK_ICON_PX.min, range::DOCK_ICON_PX.max)
    );
}

#[test]
fn each_row_writes_what_it_reads() {
    for r in ROWS {
        let mut s = Settings::default();
        let samples: Vec<Value> = match r.control {
            Control::Toggle => vec![Value::Bool(true), Value::Bool(false)],
            Control::Slider { num, integer, .. } => {
                let mid = clamp_num(&num, (num.min + num.max) / 2.0, integer);
                vec![Value::Num(num.min), Value::Num(num.max), Value::Num(mid)]
            }
            Control::Choice(opts) => opts.iter().map(|o| Value::Name(o.name.into())).collect(),
            Control::Text { presets } => presets
                .iter()
                .map(|(v, _)| Value::Name((*v).into()))
                .collect(),
        };
        for v in samples {
            assert!(set(&mut s, r.key, &v), "{}: {v:?} refused", r.key);
            let back = get(&s, r.key).unwrap();
            match (&v, &back) {
                (Value::Num(a), Value::Num(b)) => {
                    assert!((a - b).abs() < 1e-6, "{}: {a} -> {b}", r.key)
                }
                _ => assert_eq!(v, back, "{}", r.key),
            }
        }
    }
}

#[test]
fn the_battery_row_is_a_toggle_of_the_top_bar_page_that_starts_on() {
    let r = row_of("top_bar.battery").expect("a battery row");
    assert_eq!((r.page, r.card), (Page::TopBar, "Items"));
    assert!(matches!(r.control, Control::Toggle));
    let mut s = Settings::default();
    assert_eq!(get(&s, "top_bar.battery"), Some(Value::Bool(true)));
    assert!(set(&mut s, "top_bar.battery", &Value::Bool(false)));
    assert!(!s.top_bar.battery && s.top_bar.volume && s.top_bar.network);
    assert!(
        !set(&mut s, "top_bar.battery", &Value::Name("on".into())),
        "a wrong kind changes nothing"
    );
    assert!(!s.top_bar.battery);
}

#[test]
fn the_display_row_is_a_toggle_of_the_top_bar_items_card_that_starts_on() {
    let r = row_of("top_bar.display").expect("a display row");
    assert_eq!(
        (r.page, r.card, r.label),
        (Page::TopBar, "Items", "Display")
    );
    assert!(matches!(r.control, Control::Toggle) && r.gate.is_none());
    let mut s = Settings::default();
    assert_eq!(get(&s, "top_bar.display"), Some(Value::Bool(true)));
    assert!(set(&mut s, "top_bar.display", &Value::Bool(false)));
    assert!(!s.top_bar.display && s.top_bar.volume && s.top_bar.network);
    assert!(
        !set(&mut s, "top_bar.display", &Value::Name("on".into())),
        "a wrong kind changes nothing"
    );
    assert!(!s.top_bar.display);
}

#[test]
fn the_tray_row_is_a_toggle_of_the_top_bar_items_card_that_is_no_longer_called_experimental() {
    let r = row_of("top_bar.tray").expect("a tray row");
    assert_eq!(
        (r.page, r.card, r.label),
        (Page::TopBar, "Items", "Tray icons")
    );
    assert!(matches!(r.control, Control::Toggle) && r.gate.is_none());
    assert!(r.hint.starts_with("dbb hosts the tray."), "{}", r.hint);
    assert!(!r.hint.to_ascii_lowercase().contains("experimental"));
    assert!(r
        .hint
        .ends_with("Third-party docks and bars don't reserve space while this is on."));
    let mut s = Settings::default();
    assert_eq!(
        get(&s, "top_bar.tray"),
        Some(Value::Bool(false)),
        "off in the code defaults (the release defaults turn it on)"
    );
    assert!(set(&mut s, "top_bar.tray", &Value::Bool(true)));
    assert!(s.top_bar.tray && s.top_bar.battery);
    assert!(
        !set(&mut s, "top_bar.tray", &Value::Name("on".into())),
        "a wrong kind changes nothing"
    );
    assert!(s.top_bar.tray);
}

#[test]
fn the_start_button_row_is_a_toggle_of_the_dock_icons_card_that_starts_off() {
    let r = row_of("dock.start_button").expect("a Start button row");
    assert_eq!(
        (r.page, r.card, r.label),
        (Page::Dock, "Icons", "Start button")
    );
    assert!(matches!(r.control, Control::Toggle) && r.gate.is_none());
    let mut s = Settings::default();
    assert_eq!(
        get(&s, "dock.start_button"),
        Some(Value::Bool(false)),
        "off by default"
    );
    assert!(set(&mut s, "dock.start_button", &Value::Bool(true)));
    assert!(s.dock.start_button);
    assert!(
        !set(&mut s, "dock.start_button", &Value::Name("on".into())),
        "a wrong kind changes nothing"
    );
    assert!(s.dock.start_button);
}

#[test]
fn the_top_bar_background_rows_are_a_toggle_and_a_percent_slider_in_the_backgrounds_card() {
    let (toggle, slider) = (
        row_of("top_bar.background").unwrap(),
        row_of("top_bar.background_opacity").unwrap(),
    );
    assert_eq!(
        (toggle.page, toggle.card, slider.page, slider.card),
        (Page::TopBar, "Backgrounds", Page::TopBar, "Backgrounds")
    );
    assert!(matches!(toggle.control, Control::Toggle));
    let Control::Slider {
        num, integer, unit, ..
    } = slider.control
    else {
        panic!("a slider")
    };
    assert_eq!(
        (num.min, num.max, num.default, integer, unit),
        (0.0, 100.0, 70.0, true, " %")
    );
    let mut s = Settings::default();
    assert_eq!(
        get(&s, "top_bar.background"),
        Some(Value::Bool(false)),
        "off by default"
    );
    // The opacity serves the plates too, so it never waits for the whole-bar switch.
    assert!(is_enabled(toggle, &s) && is_enabled(slider, &s));
    assert!(set(&mut s, "top_bar.background", &Value::Bool(true)));
    assert!(set(
        &mut s,
        "top_bar.background_opacity",
        &Value::Num(250.0)
    ));
    assert_eq!(s.top_bar.background_opacity, 100);
    assert!(set(&mut s, "top_bar.background_opacity", &Value::Num(33.4)));
    assert_eq!(
        get(&s, "top_bar.background_opacity"),
        Some(Value::Num(33.0))
    );
    assert!(!set(
        &mut s,
        "top_bar.background_opacity",
        &Value::Bool(true)
    ));
}

#[test]
fn every_element_has_its_own_background_toggle_that_starts_off() {
    let keys = [
        "windows", "app", "clock", "tray", "display", "volume", "network", "battery", "bell",
    ]
    .map(|k| format!("top_bar.item_background.{k}"));
    let mut s = Settings::default();
    for key in &keys {
        let r = row_of(key).unwrap_or_else(|| panic!("{key} has no row"));
        assert_eq!((r.page, r.card), (Page::TopBar, "Backgrounds"), "{key}");
        assert!(
            matches!(r.control, Control::Toggle) && r.gate.is_none(),
            "{key}"
        );
        assert_eq!(
            get(&s, key),
            Some(Value::Bool(false)),
            "{key} is off by default"
        );
    }
    assert!(!s.top_bar.item_background.any());
    // Each toggle writes its own field and no other.
    for (i, key) in keys.iter().enumerate() {
        assert!(set(&mut s, key, &Value::Bool(true)));
        let on = keys
            .iter()
            .filter(|k| get(&s, k) == Some(Value::Bool(true)))
            .count();
        assert_eq!(on, i + 1, "{key}");
    }
    assert!(
        s.top_bar.item_background.windows
            && s.top_bar.item_background.bell
            && !s.top_bar.background
    );
    assert!(
        !set(&mut s, &keys[0], &Value::Num(1.0)),
        "a wrong kind changes nothing"
    );
}

#[test]
fn a_row_changes_only_its_own_key() {
    let base = Settings::default();
    for r in ROWS {
        let Control::Toggle = r.control else { continue };
        let mut s = base.clone();
        let Some(Value::Bool(now)) = get(&s, r.key) else {
            panic!()
        };
        assert!(set(&mut s, r.key, &Value::Bool(!now)));
        let keys = dbb_config::changed_keys(&base, &s);
        assert_eq!(keys, [r.key], "{}", r.key);
    }
}

#[test]
fn numbers_are_clamped_to_the_range_and_pixels_rounded() {
    let mut s = Settings::default();
    assert!(set(&mut s, "dock.icon_px", &Value::Num(5000.0)));
    assert_eq!(s.dock.icon_px, 112);
    assert!(set(&mut s, "dock.icon_px", &Value::Num(-3.0)));
    assert_eq!(s.dock.icon_px, 24);
    assert!(set(&mut s, "dock.icon_px", &Value::Num(60.6)));
    assert_eq!(s.dock.icon_px, 61);
    assert!(set(&mut s, "glass.opacity", &Value::Num(1.5)));
    assert_eq!(s.glass.opacity, 1.0);
    assert!(set(&mut s, "dock.magnification", &Value::Num(f64::NAN)));
    assert!(
        (s.dock.magnification - 1.6).abs() < 1e-6,
        "NaN gives the default"
    );
    let n = range::GLASS_APPEARANCE;
    assert_eq!(clamp_num(&n, 0.25, false), 0.25);
    assert_eq!(clamp_num(&n, 7.0, false), 1.0);
}

#[test]
fn a_wrong_kind_an_unknown_name_or_an_unknown_key_changes_nothing() {
    let mut s = Settings::default();
    let before = s.clone();
    assert!(!set(&mut s, "dock.icon_px", &Value::Bool(true)));
    assert!(!set(&mut s, "dock.label", &Value::Num(1.0)));
    assert!(!set(
        &mut s,
        "dock.hover_effect",
        &Value::Name("spin".into())
    ));
    assert!(!set(&mut s, "dock.hover_effect", &Value::Bool(true)));
    assert!(!set(&mut s, "clock.format", &Value::Name("  ".into())));
    assert!(!set(&mut s, "glass.sparkle", &Value::Bool(true)));
    assert!(!set(&mut s, "dock.pinned", &Value::Bool(true)));
    assert_eq!(s, before);
    assert_eq!(get(&s, "glass.sparkle"), None);
}

#[test]
fn magnification_is_usable_only_with_the_magnify_effect() {
    let r = row_of("dock.magnification").unwrap();
    let mut s = Settings::default();
    assert!(is_enabled(r, &s));
    for (effect, on) in [
        ("lift", false),
        ("grow", false),
        ("none", false),
        ("magnify", true),
    ] {
        assert!(set(
            &mut s,
            "dock.hover_effect",
            &Value::Name(effect.into())
        ));
        assert_eq!(is_enabled(r, &s), on, "{effect}");
    }
    assert!(is_enabled(row_of("dock.label").unwrap(), &s));
}

#[test]
fn the_name_label_rows_are_usable_only_while_the_label_is_shown() {
    let keys = [
        "dock.label_weight",
        "dock.label_px",
        "dock.label_shadow",
        "dock.label_style",
        "dock.label_offset_px",
    ];
    let mut s = Settings::default();
    for k in keys {
        assert!(is_enabled(row_of(k).unwrap(), &s), "{k}");
        assert_eq!(row_of(k).unwrap().card, "Name label");
    }
    assert!(set(&mut s, "dock.label", &Value::Bool(false)));
    for k in keys {
        assert!(!is_enabled(row_of(k).unwrap(), &s), "{k}");
    }
    assert!(
        is_enabled(row_of("dock.label").unwrap(), &s),
        "the switch itself stays usable"
    );
    // The label sliders hold the config's ranges.
    let Control::Slider { num, .. } = row_of("dock.label_px").unwrap().control else {
        panic!()
    };
    assert_eq!((num.min, num.max, num.default), (9.0, 24.0, 13.0));
    assert!(set(&mut s, "dock.label_px", &Value::Num(99.0)));
    assert_eq!(s.dock.label_px, 24);
}

#[test]
fn the_clock_format_keeps_a_custom_picture_trimmed() {
    let mut s = Settings::default();
    assert!(set(
        &mut s,
        "clock.format",
        &Value::Name(" ddd d MMM HH:mm ".into())
    ));
    assert_eq!(s.clock.format, "ddd d MMM HH:mm");
}
