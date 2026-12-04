use serde_json::Value;

use super::json::{ignored_keys, CHANGED_IN_V2};
use super::*;

#[test]
fn defaults_round_trip() {
    let defaults = Settings::default();
    let back = from_json(&to_json(&defaults), &Settings::default()).unwrap();
    for f in FIELDS {
        assert!(f.is_default(&back, &defaults), "{} drifted", f.key);
    }
    assert_eq!(to_json(&back), to_json(&defaults));
}

#[test]
fn json_has_stable_order_and_short_numbers() {
    let text = to_json(&Settings::default());
    let keys: Vec<&str> = text
        .lines()
        .filter_map(|l| l.trim().split('"').nth(1))
        .collect();
    assert_eq!(keys[0], "version");
    assert_eq!(keys[1], "size_w_px");
    assert_eq!(*keys.last().unwrap(), "test_card");
    assert!(text.contains("\"version\": 2,"));
    assert!(text.contains("\"appearance\": 0.5,"));
    assert!(text.contains("\"opacity\": 1.0,"));
    assert!(text.contains("\"scheme_mode\": \"auto\","));
    // The live backdrop is a runtime mode, never a saved setting.
    assert!(!text.contains("live"));
    // Removed keys are gone.
    for removed in [
        "blur_half_res",
        "blur_sigma_px",
        "lens_depth_px",
        "rim_falloff",
    ] {
        assert!(!text.contains(removed), "{removed}");
    }
}

#[test]
fn partial_file_keeps_defaults() {
    let s = from_json(
        "{ \"corner_radius_px\": 20, \"test_card\": \"dark\" }",
        &Settings::default(),
    )
    .unwrap();
    assert_eq!(s.glass.corner_radius_px, 20.0);
    assert_eq!(s.card, Card::Dark);
    assert_eq!(s.glass.lens_depth_rel, 0.24);
    assert_eq!(s.scheme_mode, SchemeMode::Auto);
}

#[test]
fn old_version_one_file_still_loads() {
    let old = r#"{
        "version": 1, "size_w_px": 300, "lens_depth_px": 48, "blur_sigma_px": 2,
        "rim_falloff": 3, "spec_strength": 0.8, "light_elevation_deg": 30,
        "light_azimuth_deg": 225, "blur_enabled": false, "blur_half_res": true,
        "test_card": "light",
        "rim_width_px": 12, "fresnel": 1.4, "dispersion": 0.04,
        "f0": 0.08, "lens_height_px": 60, "margin_px": 6, "ref_fresnel": 0.9
    }"#;
    let defaults = Settings::default();
    let s = from_json(old, &defaults).unwrap();
    assert_eq!(s.glass.size_px[0], 300.0);
    assert!(!s.blur_enabled);
    assert_eq!(s.card, Card::Light);
    assert!((s.light_azimuth() - 225.0).abs() < 1e-3);
    // Keys the old file never had keep the new defaults.
    assert_eq!(s.glass.appearance, 0.5);
    assert_eq!(s.glass.lens_depth_rel, 0.24);
    assert_eq!(s.glass.opacity, 1.0);
    // Keys whose meaning changed (the old rim width, Fresnel gain, dispersion factor) are
    // not applied: the new defaults stay.
    assert_eq!(s.glass.rim_width_px, defaults.glass.rim_width_px);
    assert_eq!(s.glass.fresnel, defaults.glass.fresnel);
    assert_eq!(s.glass.dispersion, defaults.glass.dispersion);
    // Keys that kept their meaning are applied.
    assert_eq!(s.glass.f0, 0.08);
    assert_eq!(s.glass.lens_height_px, 60.0);
    assert_eq!(s.glass.margin_px, 6);
    assert_eq!(s.reference.fresnel, 0.9);
}

#[test]
fn version_two_files_and_files_without_a_version_apply_those_keys() {
    for head in ["\"version\": 2,", "\"version\": 3,", ""] {
        let text =
            format!("{{ {head} \"rim_width_px\": 3.0, \"fresnel\": 0.5, \"dispersion\": 0.01 }}");
        let s = from_json(&text, &Settings::default()).unwrap();
        assert_eq!(s.glass.rim_width_px, 3.0, "{head}");
        assert_eq!(s.glass.fresnel, 0.5, "{head}");
        assert!((s.glass.dispersion - 0.01).abs() < 1e-7, "{head}");
    }
    assert!(from_json("{ \"version\": \"one\" }", &Settings::default()).is_err());
    // Every key the skip list names is a real table key.
    for k in CHANGED_IN_V2 {
        assert!(FIELDS.iter().any(|f| f.key == *k), "{k}");
    }
    assert_eq!(
        ignored_keys(
            serde_json::from_str::<Value>("{ \"fresnel\": 1, \"f0\": 0.1 }")
                .unwrap()
                .as_object()
                .unwrap(),
            1
        ),
        vec!["fresnel"]
    );
}

#[test]
fn loaded_numbers_are_clamped_to_their_table_range() {
    let s = from_json(
        r#"{ "rim_width_px": 99, "size_w_px": 99999, "size_h_px": -5, "opacity": -3,
             "margin_px": 500, "appearance": 7, "blur_scale": -1, "light_azimuth_deg": -50 }"#,
        &Settings::default(),
    )
    .unwrap();
    assert_eq!(s.glass.rim_width_px, 6.0);
    assert_eq!(s.glass.size_px, [1200.0, 24.0]);
    assert_eq!(s.glass.opacity, 0.0);
    assert_eq!(s.glass.margin_px, 16);
    assert_eq!(s.glass.appearance, 1.0);
    assert_eq!(s.glass.blur_scale, 0.0);
    // -50 degrees clamps to 0: the light points right.
    assert!((s.glass.light_dir[0] - 1.0).abs() < 1e-6 && s.glass.light_dir[1].abs() < 1e-6);
    // Whatever a field is, a value far out of range loads inside its range.
    for f in FIELDS {
        for wild in [
            f64::from(f.max) * 10.0 + 1000.0,
            f64::from(f.min) * 10.0 - 1000.0,
        ] {
            let text = format!("{{ \"{}\": {wild} }}", f.key);
            let s = from_json(&text, &Settings::default()).unwrap();
            let v = (f.get)(&s);
            assert!(
                v >= f.min - 1e-4 && v <= f.max + 1e-4,
                "{} = {v} outside [{}, {}]",
                f.key,
                f.min,
                f.max
            );
        }
    }
}

#[test]
fn bad_values_are_errors() {
    assert!(from_json("{ \"f0\": \"x\" }", &Settings::default()).is_err());
    assert!(from_json("{ \"test_card\": \"pink\" }", &Settings::default()).is_err());
    assert!(from_json("{ \"scheme_mode\": \"blue\" }", &Settings::default()).is_err());
    assert!(from_json("[1]", &Settings::default()).is_err());
}

#[test]
fn scheme_mode_round_trips() {
    for mode in SchemeMode::ALL {
        let s = Settings {
            scheme_mode: mode,
            ..Settings::default()
        };
        let back = from_json(&to_json(&s), &Settings::default()).unwrap();
        assert_eq!(back.scheme_mode, mode);
    }
}

#[test]
fn demo_keys_round_trip_and_sit_before_test_card() {
    let defaults = Settings::default();
    assert!(!defaults.layers_demo && defaults.demo_glass_button);
    let s = Settings {
        layers_demo: true,
        demo_glass_button: false,
        demo_button_under_icons: true,
        demo_icons_under_panel: true,
        ..Settings::default()
    };
    let text = to_json(&s);
    let keys: Vec<&str> = text
        .lines()
        .filter_map(|l| l.trim().split('"').nth(1))
        .collect();
    let at = |k: &str| keys.iter().position(|x| *x == k).unwrap();
    for key in [
        "layers_demo",
        "demo_glass_button",
        "demo_button_under_icons",
        "demo_icons_under_panel",
    ] {
        assert!(at(key) < at("test_card"), "{key}");
    }
    assert_eq!(*keys.last().unwrap(), "test_card");
    let back = from_json(&text, &Settings::default()).unwrap();
    assert!(back.layers_demo && !back.demo_glass_button);
    assert!(back.demo_button_under_icons && back.demo_icons_under_panel);
    // An old file without the keys keeps the defaults.
    let old = from_json("{ \"version\": 2 }", &Settings::default()).unwrap();
    assert!(!old.layers_demo && old.demo_glass_button);
}

#[test]
fn the_demo_and_the_reference_shader_exclude_each_other() {
    let s = from_json(
        "{ \"layers_demo\": true, \"reference_shader\": true }",
        &Settings::default(),
    )
    .unwrap();
    assert!(s.layers_demo && !s.use_reference);
    let s = from_json("{ \"reference_shader\": true }", &Settings::default()).unwrap();
    assert!(s.use_reference);
}

#[test]
fn light_angles_round_trip() {
    let mut s = Settings::default();
    let az = s.light_azimuth();
    assert!((az - 270.0).abs() < 1e-3);
    let before = s.glass.light_dir;
    s.set_light_azimuth(az);
    // Only xy is used by the shader: the direction survives, z is left alone.
    let len = before[0].hypot(before[1]);
    for i in 0..2 {
        assert!((s.glass.light_dir[i] - before[i] / len).abs() < 1e-5);
    }
    assert_eq!(s.glass.light_dir[2], before[2]);
    s.set_light_azimuth(90.0);
    assert!((s.glass.light_dir[1] - 1.0).abs() < 1e-6);
}

#[test]
fn resolve_gives_the_slider_points() {
    // 400x160 glass: sigma 1.5 / 3 / 40 px at appearance 0 / 0.5 / 1.
    let sigma_at = |appearance: f32| {
        let mut s = Settings::default();
        s.glass.appearance = appearance;
        s.effective_glass().resolve().sigma_px
    };
    for (appearance, want) in [(0.0, 1.5), (0.5, 3.0), (1.0, 40.0)] {
        let got = sigma_at(appearance);
        assert!((got - want).abs() < 1e-3, "appearance {appearance}: {got}");
    }
}

#[test]
fn blur_checkbox_turns_the_blur_off() {
    let mut s = Settings::default();
    assert!(s.effective_glass().resolve().blurs());
    s.blur_enabled = false;
    assert!(!s.effective_glass().resolve().blurs());
    assert_eq!(s.effective_glass().resolve().blur_reach_px(), 0);
}
