use super::*;

fn look() -> SettingsLook {
    SettingsLook {
        appearance: 0.5,
        scheme: 1.0,
        opacity: 1.0,
        edge_dark: 0.5,
        blur: 1.0,
        refraction: 1.0,
        high_contrast: false,
    }
}

const SIZE: [f32; 2] = [180.0, 30.0];

fn params(look: &SettingsLook) -> GlassParams {
    base_params(look, SIZE, 15.0, 96)
}

#[test]
fn the_defaults_leave_the_glass_defaults_alone() {
    let d = GlassParams::default();
    let p = params(&look());
    assert_eq!(
        (p.size_px, p.corner_radius_px, p.margin_px),
        (SIZE, 15.0, 0)
    );
    assert_eq!(
        (p.blur_scale, p.lens_disp_rel),
        (d.blur_scale, d.lens_disp_rel)
    );
    assert_eq!((p.opacity, p.appearance, p.edge_dark), (1.0, 0.5, 0.5));
    assert_eq!((p.scheme, p.rim_peak), (1.0, d.rim_peak));
    // At 96 dpi the hairlines are half the 2x values, but never under the floor.
    assert_eq!(
        p.rim_width_px,
        (d.rim_width_px / 2.0).max(HAIRLINE_FLOOR_PX)
    );
    assert!(!p.overlay);
}

#[test]
fn each_setting_changes_its_own_parameter() {
    let d = GlassParams::default();
    let p = params(&SettingsLook {
        appearance: 0.2,
        ..look()
    });
    assert_eq!(p.appearance, 0.2);
    let p = params(&SettingsLook {
        opacity: 0.4,
        ..look()
    });
    assert_eq!(p.opacity, 0.4);
    let p = params(&SettingsLook {
        edge_dark: 0.9,
        ..look()
    });
    assert_eq!(p.edge_dark, 0.9);
    let p = params(&SettingsLook {
        blur: 0.5,
        ..look()
    });
    assert_eq!(p.blur_scale, 0.5 * d.blur_scale);
    let p = params(&SettingsLook {
        refraction: 2.0,
        ..look()
    });
    assert_eq!(p.lens_disp_rel, 2.0 * d.lens_disp_rel);
    let dark = params(&SettingsLook {
        scheme: 0.0,
        ..look()
    });
    assert_eq!(dark.scheme, 0.0);
    assert!(dark.shadow_opacity > params(&look()).shadow_opacity);
}

#[test]
fn negative_blur_and_refraction_count_as_zero_and_the_scheme_is_clamped() {
    let p = params(&SettingsLook {
        blur: -1.0,
        refraction: -1.0,
        scheme: 3.0,
        ..look()
    });
    assert_eq!((p.blur_scale, p.lens_disp_rel, p.scheme), (0.0, 0.0, 1.0));
}

#[test]
fn high_contrast_is_a_plain_edge() {
    let p = params(&SettingsLook {
        high_contrast: true,
        edge_dark: 0.0,
        ..look()
    });
    assert_eq!(p.edge_dark, 1.0);
    assert_eq!(
        (p.rim_peak, p.glow_top, p.glow_bottom, p.shadow_opacity),
        (0.0, 0.0, 0.0, 0.0)
    );
}

#[test]
fn without_lens_keeps_the_edge_light_and_flatten_drops_it() {
    let p = params(&look());
    let b = without_lens(p.clone());
    assert_eq!(
        (b.lens_disp_rel, b.chroma_max, b.dispersion, b.spill),
        (0.0, 0.0, 0.0, 0.0)
    );
    assert_eq!(
        (b.rim_peak, b.edge_dark, b.blur_scale),
        (p.rim_peak, p.edge_dark, p.blur_scale)
    );
    let f = flatten(p);
    assert_eq!(
        (f.lens_disp_rel, f.lens_height_px, f.rim_peak, f.edge_dark),
        (0.0, 0.0, 0.0, 0.0)
    );
    assert_eq!(
        (f.shadow_opacity, f.glow_top, f.glow_bottom),
        (0.0, 0.0, 0.0)
    );
}

#[test]
fn the_fit_shrinks_the_shadow_then_drops_it_then_the_dark_line() {
    let p = params(&look());
    let wide = p.resolve().margin as i32;
    assert_eq!(
        fit_params(p.clone(), wide).unwrap().shadow_opacity,
        p.shadow_opacity
    );
    let tight = fit_params(p.clone(), wide - 1).unwrap();
    assert!(tight.shadow_radius_rel < p.shadow_radius_rel);
    assert!(i64::from(tight.resolve().margin) < i64::from(wide));
    // Not even the 2 px minimum margin fits.
    assert!(fit_params(p.clone(), 0).is_none());
    let empty = GlassParams {
        size_px: [0.0, 10.0],
        ..p
    };
    assert!(fit_params(empty, 100).is_none());
}
