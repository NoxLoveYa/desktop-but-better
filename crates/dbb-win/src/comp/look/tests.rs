use super::*;

const LIGHT: Veil = Veil {
    amount: 0.25,
    base: [0.59, 0.59, 0.60],
    slope: 0.53,
};

/// Applies a matrix to a straight RGB colour as the colour matrix effect does.
fn apply(m: &[f32; 20], rgb: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|c| (0..3).map(|r| rgb[r] * m[r * 4 + c]).sum::<f32>() + m[16 + c])
}

fn luma(rgb: [f32; 3]) -> f32 {
    (0..3).map(|c| rgb[c] * LUMA[c]).sum()
}

#[test]
fn extra_sigma_adds_in_quadrature_and_stops_at_the_floor() {
    assert_eq!(extra_blur_sigma(0.0), 0.0);
    assert_eq!(extra_blur_sigma(3.0), 0.0);
    assert_eq!(extra_blur_sigma(HOST_BLUR_SIGMA_PX), 0.0);
    assert_eq!(extra_blur_sigma(f32::NAN), 0.0);
    assert_eq!(extra_blur_sigma(-40.0), 0.0);
    // The S1a table: sigma_e 10, 20, 40 gave 31.1, 35.6, 49.7 predicted.
    for e in [3.0f32, 10.0, 20.0, 40.0] {
        let total = (HOST_BLUR_SIGMA_PX * HOST_BLUR_SIGMA_PX + e * e).sqrt();
        assert!((extra_blur_sigma(total) - e).abs() < 1e-3, "{e}");
    }
}

#[test]
fn matrix_is_the_veil_formula() {
    // The S1a check: a 0.25, slope 0.5, base 0.1 over a 40 | 215 step gave 40.9 | 194.0.
    let veil = Veil {
        amount: 0.25,
        base: [0.1; 3],
        slope: 0.5,
    };
    let m = color_matrix(1.0, veil);
    for (grey, expected) in [(40.0 / 255.0, 41.0), (215.0 / 255.0, 194.0)] {
        let out = apply(&m, [grey; 3]);
        assert!(
            (out[0] * 255.0 - expected).abs() < 1.0,
            "{} vs {expected}",
            out[0] * 255.0
        );
    }
    // Colour backdrop: (1 - a) B + a * slope * luma(B) + a * base, per channel.
    let b = [0.8f32, 0.3, 0.1];
    let out = apply(&m, b);
    for c in 0..3 {
        let want = 0.75 * b[c] + 0.25 * 0.5 * luma(b) + 0.25 * 0.1;
        assert!((out[c] - want).abs() < 1e-5, "{c}");
    }
    // Alpha passes through, untouched by the offset row.
    assert_eq!(m[15], 1.0);
    assert_eq!(&m[12..15], &[0.0, 0.0, 0.0]);
    assert_eq!(m[19], 0.0);
}

#[test]
fn saturation_zero_gives_grey_and_one_changes_nothing() {
    let none = Veil {
        amount: 0.0,
        base: [0.0; 3],
        slope: 0.0,
    };
    let grey = apply(&color_matrix(0.0, none), [0.9, 0.2, 0.4]);
    assert!(grey
        .iter()
        .all(|c| (c - luma([0.9, 0.2, 0.4])).abs() < 1e-5));
    let same = apply(&color_matrix(1.0, none), [0.9, 0.2, 0.4]);
    assert!(same
        .iter()
        .zip([0.9, 0.2, 0.4])
        .all(|(a, b)| (a - b).abs() < 1e-6));
    // Saturation keeps luma, so the veil sees the backdrop's luma whatever s is.
    let a = apply(&color_matrix(1.5, LIGHT), [0.5; 3]);
    let b = apply(&color_matrix(0.5, LIGHT), [0.5; 3]);
    assert!(
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5),
        "greys stay put"
    );
    // NaN saturation counts as 1.
    assert_eq!(color_matrix(f32::NAN, LIGHT), color_matrix(1.0, LIGHT));
}

#[test]
fn neutral_look_needs_no_nodes() {
    let none = Veil {
        amount: 0.0,
        base: [0.5; 3],
        slope: 0.3,
    };
    let look = GlassLook {
        extra_sigma_px: 0.0,
        saturation: 1.0,
        veil: none,
        opacity: 1.0,
        fallback: [0.0, 0.0, 0.0, 1.0],
    };
    assert!(look.graph().is_plain());
    let veiled = GlassLook {
        veil: LIGHT,
        ..look
    };
    assert_eq!(veiled.graph().blur_sigma_px, None);
    assert!(veiled.graph().matrix.is_some());
    let blurred = GlassLook {
        extra_sigma_px: 12.0,
        ..look
    };
    assert_eq!(blurred.graph().blur_sigma_px, Some(12.0));
    assert_eq!(blurred.graph().matrix, None);
}

#[test]
fn fallback_is_opaque_and_matches_the_overlay_body() {
    for scheme in [0.0f32, 0.3, 1.0] {
        let p = GlassParams {
            scheme,
            ..GlassParams::default()
        };
        let look = GlassLook::from_params(&p);
        assert_eq!(
            look.fallback[3], 1.0,
            "opaque: a lower alpha leaks the sharp desktop"
        );
        assert!(look.fallback[..3].iter().all(|c| (0.0..=1.0).contains(c)));
        let body = p.resolve().overlay_body;
        let l = luma([look.fallback[0], look.fallback[1], look.fallback[2]]);
        assert!((l - body).abs() < 1e-4, "scheme {scheme}: {l} vs {body}");
    }
    // Dark is darker than light.
    let dark = fallback_tint(0.0, LIGHT);
    let light = fallback_tint(1.0, LIGHT);
    assert!(dark[1] < light[1]);
}

#[test]
fn from_params_follows_appearance_scheme_and_overlay() {
    // 160 px glass at appearance 1: sigma 40 px, over the floor: extra sqrt(40^2 - 29.5^2).
    let tinted = GlassParams {
        size_px: [400.0, 160.0],
        appearance: 1.0,
        ..GlassParams::default()
    };
    let look = GlassLook::from_params(&tinted);
    assert!(
        (look.extra_sigma_px - 27.0).abs() < 0.1,
        "{}",
        look.extra_sigma_px
    );
    assert!((look.veil.amount - 0.27).abs() < 1e-5);
    // A dock-sized glass at the default appearance is under the floor: no blur node.
    let dock = GlassParams {
        size_px: [600.0, 79.0],
        ..GlassParams::default()
    };
    assert_eq!(GlassLook::from_params(&dock).extra_sigma_px, 0.0);
    // The overlay flag zeroes the resolved sigma; the look ignores it.
    let overlay = GlassParams {
        overlay: true,
        ..tinted.clone()
    };
    assert_eq!(GlassLook::from_params(&overlay), look);
    // Scheme moves the veil colour.
    let dark = GlassLook::from_params(&GlassParams {
        scheme: 0.0,
        ..tinted.clone()
    });
    assert!(dark.veil.base[0] < look.veil.base[0]);
    // Opacity is clamped.
    let faint = GlassParams {
        opacity: 3.0,
        ..tinted
    };
    assert_eq!(GlassLook::from_params(&faint).opacity, 1.0);
}
