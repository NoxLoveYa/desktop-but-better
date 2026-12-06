use super::*;

#[test]
fn unknown_keys_are_ignored() {
    let p = parse(
        r#"{"future": 1, "dock": {"icon_px": 60, "sparkle": true}, "glass": {"foo": "bar"}}"#,
    )
    .unwrap();
    assert_eq!(p.settings.dock.icon_px, 60);
    assert_eq!(p.settings.glass, Glass::default());
    assert!(p.warnings.is_empty());
}

#[test]
fn bad_values_fall_back_to_the_default_with_a_warning() {
    let p = parse(
        r#"{
                "glass": { "mode": "plasma", "appearance": "high", "scheme": 3 },
                "top_bar": { "enabled": "yes", "height_px": null },
                "dock": { "hover_effect": "spin", "label": 1, "pinned": 5, "icon_px": [] },
                "clock": { "format": "", "seconds": "no" },
                "monitors": "none",
                "start_at_signin": "true"
            }"#,
    )
    .unwrap();
    assert_eq!(p.settings, Settings::default());
    for key in [
        "glass.mode",
        "glass.appearance",
        "glass.scheme",
        "top_bar.enabled",
        "top_bar.height_px",
        "dock.hover_effect",
        "dock.label",
        "dock.pinned",
        "dock.icon_px",
        "clock.format",
        "clock.seconds",
        "monitors",
        "start_at_signin",
    ] {
        assert!(
            p.warnings.iter().any(|w| w.starts_with(&format!("{key}:"))),
            "no warning for {key}: {:?}",
            p.warnings
        );
    }
    assert_eq!(p.warnings.len(), 13);
}

#[test]
fn one_bad_value_does_not_touch_the_others() {
    let p =
        parse(r#"{"dock": {"icon_px": "big", "height_px": 100, "hover_effect": "grow"}}"#).unwrap();
    assert_eq!(p.settings.dock.icon_px, 56);
    assert_eq!(p.settings.dock.height_px, 100);
    assert_eq!(p.settings.dock.hover_effect, HoverEffect::Grow);
    assert_eq!(p.warnings.len(), 1);
}

#[test]
fn numbers_are_clamped_to_their_range() {
    let p = parse(
        r#"{"glass": {"appearance": 7, "opacity": -1},
                "top_bar": {"height_px": 500},
                "dock": {"icon_px": 1, "height_px": 1000, "magnification": 9.5}}"#,
    )
    .unwrap();
    assert_eq!(p.settings.glass.appearance, 1.0);
    assert_eq!(p.settings.glass.opacity, 0.0);
    assert_eq!(p.settings.top_bar.height_px, 64);
    assert_eq!(p.settings.dock.icon_px, 24);
    assert_eq!(p.settings.dock.height_px, 128);
    assert_eq!(p.settings.dock.magnification, 2.0);
    assert_eq!(p.warnings.len(), 6);
}

#[test]
fn the_scales_default_to_three_quarters_and_three_fifths_and_are_clamped() {
    let d = Settings::default();
    assert_eq!((d.top_bar.scale, d.dock.scale), (0.75, 0.6));
    // A file written before the keys existed (all px keys explicit) reads with the default scales.
    let p = parse(r#"{"top_bar": {"height_px": 37}, "dock": {"height_px": 79, "icon_px": 56}}"#)
        .unwrap();
    assert_eq!(
        (p.settings.top_bar.scale, p.settings.dock.scale),
        (0.75, 0.6)
    );
    assert!(p.warnings.is_empty());
    let p = parse(r#"{"top_bar": {"scale": 9}, "dock": {"scale": 0.1}}"#).unwrap();
    assert_eq!(
        (p.settings.top_bar.scale, p.settings.dock.scale),
        (1.5, 0.4)
    );
    assert_eq!(p.warnings.len(), 2);
    let p = parse(r#"{"top_bar": {"scale": "big"}, "dock": {"scale": null}}"#).unwrap();
    assert_eq!(
        (p.settings.top_bar.scale, p.settings.dock.scale),
        (0.75, 0.6)
    );
    assert!(
        p.warnings.iter().any(|w| w.starts_with("top_bar.scale:"))
            && p.warnings.iter().any(|w| w.starts_with("dock.scale:"))
    );
    assert_eq!(
        changed_keys(&d, &parse(r#"{"dock": {"scale": 1}}"#).unwrap().settings),
        ["dock.scale"]
    );
}

#[test]
fn the_old_ui_scale_becomes_the_top_bar_scale_only() {
    let p = parse(r#"{"ui": {"scale": 1.2}}"#).unwrap();
    assert_eq!(
        (p.settings.top_bar.scale, p.settings.dock.scale),
        (1.2, 0.6)
    );
    assert!(p.warnings.is_empty());
    // A top_bar.scale in the file wins over the old key.
    let p = parse(r#"{"ui": {"scale": 1.2}, "top_bar": {"scale": 0.9}}"#).unwrap();
    assert_eq!(p.settings.top_bar.scale, 0.9);
    // The old key is clamped and checked like the new one.
    assert_eq!(
        parse(r#"{"ui": {"scale": 9}}"#)
            .unwrap()
            .settings
            .top_bar
            .scale,
        1.5
    );
    let p = parse(r#"{"ui": {"scale": "big"}}"#).unwrap();
    assert_eq!(p.settings.top_bar.scale, 0.75);
    assert!(p.warnings.iter().any(|w| w.starts_with("ui.scale:")));
}

#[test]
fn the_label_keys_default_to_the_old_look_and_are_parsed() {
    let d = Settings::default().dock;
    assert_eq!(
        (
            d.label_weight,
            d.label_px,
            d.label_shadow,
            d.label_style,
            d.label_offset_px
        ),
        (LabelWeight::Regular, 13, true, LabelStyle::Plain, 4)
    );
    let p = parse(
        r#"{"dock": {"label_weight": "semibold", "label_px": 18, "label_shadow": false, "label_style": "pill", "label_offset_px": 10}}"#,
    )
    .unwrap();
    let d = p.settings.dock;
    assert_eq!(
        (
            d.label_weight,
            d.label_px,
            d.label_shadow,
            d.label_style,
            d.label_offset_px
        ),
        (LabelWeight::Semibold, 18, false, LabelStyle::Pill, 10)
    );
    assert!(p.warnings.is_empty());
    // A number outside the range is clamped; a wrong name or type takes the default.
    let p = parse(r#"{"dock": {"label_px": 99, "label_offset_px": -5}}"#).unwrap();
    assert_eq!(
        (p.settings.dock.label_px, p.settings.dock.label_offset_px),
        (24, 0)
    );
    assert_eq!(p.warnings.len(), 2);
    let p = parse(r#"{"dock": {"label_px": 2}}"#).unwrap();
    assert_eq!(p.settings.dock.label_px, 9);
    let p = parse(r#"{"dock": {"label_weight": "heavy", "label_style": 1, "label_shadow": "no", "label_px": "big"}}"#).unwrap();
    assert_eq!(p.settings.dock, Dock::default());
    assert_eq!(p.warnings.len(), 4);
    assert_eq!(LabelWeight::NAMES, ["regular", "semibold", "bold"]);
    assert_eq!(LabelStyle::NAMES, ["plain", "pill"]);
    let mut s = Settings::default();
    s.dock.label_weight = LabelWeight::Bold;
    assert_eq!(
        changed_keys(&Settings::default(), &s),
        ["dock.label_weight"]
    );
}

#[test]
fn integers_accept_a_fractional_value_by_rounding() {
    let p = parse(r#"{"dock": {"icon_px": 56.6}}"#).unwrap();
    assert_eq!(p.settings.dock.icon_px, 57);
}

#[test]
fn a_section_that_is_not_an_object_takes_the_defaults() {
    let p = parse(r#"{"dock": [1], "glass": "x"}"#).unwrap();
    assert_eq!(p.settings, Settings::default());
    assert_eq!(p.warnings.len(), 2);
}

#[test]
fn pins_without_a_target_are_dropped() {
    let p = parse(r#"{"dock": {"pinned": [{"name": "x"}, 4, {"path": "a.exe"}, {"aumid": "A!B", "path": ""}]}}"#).unwrap();
    assert_eq!(
        p.settings.dock.pinned,
        vec![pin(None, Some("a.exe")), pin(Some("A!B"), None)]
    );
    assert_eq!(p.warnings.len(), 2);
}

#[test]
fn the_sync_record_keeps_only_non_empty_strings() {
    let p = parse(r#"{"dock": {"windows_pins": ["aumid:a", "", 3, "path:b"], "unpinned": 7}}"#)
        .unwrap();
    assert_eq!(p.settings.dock.windows_pins, ["aumid:a", "path:b"]);
    assert!(p.settings.dock.unpinned.is_empty());
    assert_eq!(p.warnings.len(), 1);
}

#[test]
fn text_that_is_not_an_object_is_an_error() {
    assert!(matches!(parse("[]"), Err(Error::NotObject)));
    assert!(matches!(parse("{\"dock\": "), Err(Error::Json(_))));
    assert!(matches!(parse(""), Err(Error::Json(_))));
}
