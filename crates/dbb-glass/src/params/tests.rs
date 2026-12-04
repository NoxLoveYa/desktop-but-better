//! Unit tests of the glass parameters.

use super::resolve::{MIN_RIM_POWER, VEIL_DARK_BASE, VEIL_LIGHT_BASE, VEIL_LIGHT_SLOPE};
use super::*;
use crate::blur::MAX_SIGMA;

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn resolve_sigma_follows_appearance() {
    let at = |appearance: f32| {
        GlassParams {
            appearance,
            ..GlassParams::default()
        }
        .resolve()
    };
    // 400x160 glass: the three anchor points.
    let (a0, a5, a10) = (at(0.0), at(0.5), at(1.0));
    assert!(close(a0.sigma_px, 1.5), "{}", a0.sigma_px);
    assert!(close(a5.sigma_px, 3.0), "{}", a5.sigma_px);
    assert!(close(a10.sigma_px, 40.0), "{}", a10.sigma_px);
    assert_eq!((a0.decimation, a5.decimation, a10.decimation), (1, 1, 8));
    // Geometric steps on each half: sqrt(1.5 * 3) and sqrt(3 * 40).
    let (a25, a75) = (at(0.25), at(0.75));
    assert!(close(a25.sigma_px, 2.1213), "{}", a25.sigma_px);
    assert!(close(a75.sigma_px, 10.9545), "{}", a75.sigma_px);
    assert_eq!((a25.decimation, a75.decimation), (1, 2));
    // Continuous across 0.5.
    assert!((at(0.4999).sigma_px - at(0.5001).sigma_px).abs() < 0.01);
    // Veil and chroma ends.
    assert!(close(a0.veil_amount, 0.22) && close(a5.veil_amount, 0.25));
    assert!(close(a10.veil_amount, 0.27));
    assert!(close(a0.chroma, 0.015) && a5.chroma == 0.0 && a10.chroma == 0.0);
    // Sigma is relative to the shorter side.
    let big = GlassParams {
        size_px: [800.0, 320.0],
        ..GlassParams::default()
    };
    assert!(close(big.resolve().sigma_px, 6.0));
}

#[test]
fn blur_scale_and_decimation_override() {
    let off = GlassParams {
        blur_scale: 0.0,
        ..GlassParams::default()
    };
    assert_eq!(off.resolve().sigma_px, 0.0);
    assert!(!off.resolve().blurs());
    let double = GlassParams {
        blur_scale: 2.0,
        blur_decimation: 1,
        ..GlassParams::default()
    };
    let r = double.resolve();
    assert!(close(r.sigma_px, 6.0));
    assert_eq!(r.decimation, 1);
    // Automatic decimation follows the scaled sigma.
    let auto = GlassParams {
        blur_scale: 2.0,
        ..GlassParams::default()
    };
    assert_eq!(auto.resolve().decimation, 2);
    let pinned = GlassParams::default().with_blur(2.0, 2);
    let r = pinned.resolve();
    assert!(close(r.sigma_px, 2.0));
    assert_eq!(r.decimation, 2);
    assert_eq!(
        GlassParams::default().with_blur(0.0, 0).resolve().sigma_px,
        0.0
    );
}

#[test]
fn with_blur_is_exact() {
    for size in [
        [100.0, 40.0],
        [200.0, 100.0],
        [300.0, 110.0],
        [112.0, 56.0],
        [400.0, 160.0],
    ] {
        for sigma in [0.5f32, 1.0, 2.0, 3.0, 6.0, 10.0] {
            let p = GlassParams {
                size_px: size,
                ..GlassParams::default()
            }
            .with_blur(sigma, 0);
            assert_eq!(p.resolve().sigma_px, sigma, "{size:?} sigma {sigma}");
        }
    }
}

#[test]
fn chain_settings_stay_inside_the_kernel_cap() {
    let tinted = GlassParams {
        appearance: 1.0,
        ..GlassParams::default()
    }
    .resolve();
    // The tinted end gets its true sigma: eighth resolution, 5 per pass.
    assert!(close(tinted.sigma_px, 40.0));
    assert!(close(tinted.chain_sigma_px(), 40.0));
    assert_eq!(tinted.decimation, 8);
    assert_eq!(tinted.chain_decimation(), tinted.decimation);
    let default = GlassParams::default().resolve();
    assert!(close(default.chain_sigma_px(), 3.0));
    assert_eq!(default.decimation, 1);
    let clear = GlassParams {
        appearance: 0.0,
        ..GlassParams::default()
    }
    .resolve();
    assert_eq!(clear.decimation, 1);
    // Automatic decimation keeps every sigma of the slider under the per-pass cap.
    for step in 0..=100 {
        let r = GlassParams {
            appearance: step as f32 / 100.0,
            ..GlassParams::default()
        }
        .resolve();
        assert!(r.chain_sigma_px() == r.sigma_px, "appearance {step}%");
        assert!(r.sigma_px / r.decimation as f32 <= MAX_SIGMA);
    }
    // The thresholds of the automatic rule: 4, 12 and 36 px.
    let at = |sigma: f32| {
        GlassParams::default()
            .with_blur(sigma, 0)
            .resolve()
            .decimation
    };
    assert_eq!(
        [3.9, 4.0, 11.9, 12.0, 35.9, 36.0, 80.0].map(at),
        [1, 2, 2, 4, 4, 8, 8]
    );
    // Past 80 px the chain is capped, whatever the shorter side: a 400x400 glass at
    // appearance 1 resolves to 100 px and blurs 80.
    let large = GlassParams {
        size_px: [400.0, 400.0],
        appearance: 1.0,
        ..GlassParams::default()
    }
    .resolve();
    assert!(close(large.sigma_px, 100.0));
    assert_eq!(large.decimation, 8);
    assert!(close(large.chain_sigma_px(), 80.0));
    // A pinned decimation too low for the sigma is clamped to the cap.
    let pinned = GlassParams {
        blur_decimation: 1,
        ..GlassParams {
            appearance: 1.0,
            ..GlassParams::default()
        }
    }
    .resolve();
    assert_eq!(pinned.chain_sigma_px(), MAX_SIGMA);
    // Off: no chain, no reach.
    let off = GlassParams {
        blur_scale: 0.0,
        ..GlassParams::default()
    }
    .resolve();
    assert_eq!((off.chain_sigma_px(), off.blur_reach_px()), (0.0, 0));
}

#[test]
fn blur_reach_follows_the_chain() {
    let at = |appearance: f32| {
        GlassParams {
            appearance,
            ..GlassParams::default()
        }
        .resolve()
        .blur_reach_px()
    };
    // Pad (kernel radius times decimation), the rounding of the region, 1 px of safety.
    // The draw rect is 436x196 here, a multiple of 1, 2 and 4, 4 modulo 8.
    assert_eq!(at(0.0), 6 + 1); // sigma 1.5, 1x: radius 6
    assert_eq!(at(0.5), 10 + 1); // sigma 3, 1x: radius 10
    assert_eq!(at(0.75), 36 + 1); // sigma 11, 2x: sigma 5.5, radius 18
    assert_eq!(at(1.0), 128 + 4 + 1); // sigma 40, 8x: sigma 5, radius 16; 436, 196 round up by 4
}

#[test]
fn blur_reach_counts_the_rows_the_region_is_rounded_up_by() {
    // Draw rect 4 + 80 + 4 = 88 wide, 4 + 41 + 4 = 49 high. Sigma 2 decimated px at every
    // decimation: radius 6, pad 6 * d. The region is rounded up to a multiple of d, so the
    // chain reads 49 -> 50, 52, 56 rows (1, 3, 7 more) below the draw rect than above it.
    let reach = |decimation: u32| {
        GlassParams {
            size_px: [80.0, 41.0],
            shadow_opacity: 0.0,
            ..GlassParams::default()
        }
        .with_blur(2.0 * decimation as f32, decimation)
        .resolve()
        .blur_reach_px()
    };
    assert_eq!(reach(1), 6 + 1);
    assert_eq!(reach(2), 12 + 1 + 1);
    assert_eq!(reach(4), 24 + 3 + 1);
    assert_eq!(reach(8), 48 + 7 + 1);
}

#[test]
fn margin_covers_the_dark_line() {
    let wide = GlassParams {
        shadow_opacity: 0.0,
        margin_px: 0,
        dark_width_px: 4.0,
        dark_offset_px: -1.0,
        ..GlassParams::default()
    };
    // ceil(2.5 * 4 + 1) = 11 px outside the silhouette.
    assert_eq!(wide.resolve().margin, 11);
    // No dark line, no margin for it.
    let none = GlassParams {
        edge_dark: 0.0,
        ..wide.clone()
    };
    assert_eq!(none.resolve().margin, 2);
    // The default line (1 px wide, 0.5 inside) needs no more than the minimum.
    let default = GlassParams {
        shadow_opacity: 0.0,
        margin_px: 0,
        ..GlassParams::default()
    };
    assert_eq!(default.resolve().margin, 2);
    // An offset that moves the line inward leaves the margin alone, never underflows.
    let inward = GlassParams {
        dark_offset_px: 50.0,
        ..default
    };
    assert_eq!(inward.resolve().margin, 2);
}

#[test]
fn overlay_reads_nothing_and_matches_the_body_of_its_scheme() {
    let overlay = |scheme: f32| GlassParams {
        overlay: true,
        scheme,
        spill: 0.2,
        ..GlassParams::default()
    };
    // No blur, no spill margin: the draw rect is the shadow's 18 px, spill or not.
    let r = overlay(1.0).resolve();
    assert_eq!((r.sigma_px, r.blur_reach_px(), r.margin), (0.0, 0, 18));
    assert!(!r.blurs());
    // `b0`: the veil mix at luma 0.35 (light) and 0.10 (dark) at appearance 0.5, about 0.46 and
    // 0.12 in the doc.
    assert!((r.overlay_body - 0.457).abs() < 2e-3, "{}", r.overlay_body);
    let dark = overlay(0.0).resolve().overlay_body;
    assert!((dark - 0.1185).abs() < 2e-3, "{dark}");
    // The overlay's own veil amount follows Appearance: more veil, more of the veil colour.
    let tinted = GlassParams {
        appearance: 1.0,
        ..overlay(1.0)
    };
    assert!(tinted.resolve().overlay_body > r.overlay_body);

    // Uniform: misc.z (float 46) is the flag, misc.w (47) is `b0`; spill (31) and the shadow's
    // light cut (43) are off, so the shader reads no backdrop.
    let rect = GlassParams::default().draw_rect([100, 100]);
    let pack = |p: &GlassParams| p.pack(rect, [0.0; 2], [1000, 1000], rect);
    let on = pack(&overlay(1.0));
    assert_eq!([on[46], on[31], on[43]], [1.0, 0.0, 0.0]);
    assert_eq!(on[47], r.overlay_body);
    // Off: the uniform is what it was before the overlay existed.
    let plain = pack(&GlassParams {
        spill: 0.2,
        ..GlassParams::default()
    });
    assert_eq!(
        [plain[46], plain[47], plain[31], plain[43]],
        [0.0, 0.0, 0.2, 0.7]
    );
}

#[test]
fn pack_clamps_what_the_shader_cannot_take() {
    let rect = GlassParams::default().draw_rect([100, 100]);
    let pack = |p: &GlassParams| p.pack(rect, [0.0; 2], [1000, 1000], rect);
    // rim.w = floats 23: `pow(0, 0)` is NaN, so the power has a floor.
    for power in [0.0, -1.0, f32::NAN] {
        let data = pack(&GlassParams {
            rim_power: power,
            ..GlassParams::default()
        });
        assert_eq!(data[23], MIN_RIM_POWER, "rim_power {power}");
    }
    assert_eq!(pack(&GlassParams::default())[23], 2.0);
    // Corner radius: at most half the shorter side (80 for 400x160), never negative.
    let corner = |radius: f32| {
        pack(&GlassParams {
            corner_radius_px: radius,
            ..GlassParams::default()
        })[14]
    };
    assert_eq!(
        [corner(60.0), corner(500.0), corner(-3.0), corner(f32::NAN)],
        [60.0, 80.0, 0.0, 0.0]
    );
    // Dark edge 0..1, dispersion 0..0.05 (floats 28 and 19), NaN counts as 0.
    let edge = |v: f32| {
        pack(&GlassParams {
            edge_dark: v,
            ..GlassParams::default()
        })[28]
    };
    assert_eq!(
        [edge(0.5), edge(3.0), edge(-1.0), edge(f32::NAN)],
        [0.5, 1.0, 0.0, 0.0]
    );
    let dispersion = |v: f32| {
        pack(&GlassParams {
            dispersion: v,
            ..GlassParams::default()
        })[19]
    };
    assert_eq!(
        [
            dispersion(0.02),
            dispersion(1.0),
            dispersion(-1.0),
            dispersion(f32::NAN)
        ],
        [0.02, 0.05, 0.0, 0.0]
    );
}

#[test]
fn resolve_clamps_veil_and_lens_travel() {
    // Veil amount stays 0..1 whatever veil_scale is.
    let veil = |scale: f32| {
        GlassParams {
            veil_scale: scale,
            ..GlassParams::default()
        }
        .resolve()
        .veil_amount
    };
    assert!(close(veil(1.0), 0.25));
    assert_eq!([veil(100.0), veil(-2.0), veil(f32::NAN)], [1.0, 0.0, 0.0]);
    // The lens lookup never travels further than the shorter side (160 px), so it stays
    // inside the glass and the blurred region.
    let travel = |rel: f32| {
        GlassParams {
            lens_disp_rel: rel,
            ..GlassParams::default()
        }
        .resolve()
        .lens_disp_px
    };
    assert!(close(travel(0.35), 56.0));
    assert_eq!(
        [travel(5.0), travel(-1.0), travel(f32::NAN)],
        [160.0, 0.0, 0.0]
    );
}

#[test]
fn nan_sizes_and_appearance_are_sanitised() {
    // A NaN side is an empty glass, not a glass as big as the other side.
    for size in [
        [f32::NAN, 100.0],
        [100.0, f32::NAN],
        [f32::NAN, f32::NAN],
        [-5.0, 100.0],
    ] {
        let p = GlassParams {
            size_px: size,
            ..GlassParams::default()
        };
        assert_eq!(p.draw_rect([50, 50]).w, 0, "{size:?}");
        assert_eq!(p.resolve().sigma_px, 0.0, "{size:?}");
        // `pack` must not panic on it.
        let rect = p.draw_rect([50, 50]);
        p.pack(rect, [0.0; 2], [100, 100], rect);
    }
    // A NaN appearance is the default appearance.
    let nan = GlassParams {
        appearance: f32::NAN,
        ..GlassParams::default()
    };
    assert_eq!(nan.resolve(), GlassParams::default().resolve());
    // A huge size does not overflow the draw rect.
    let huge = GlassParams {
        size_px: [1e10, 100.0],
        ..GlassParams::default()
    };
    assert_eq!(huge.draw_rect([0, 0]).w, u32::MAX);
}

#[test]
fn margin_rule() {
    // Defaults: shadow radius 14.4 + offset 3.2 -> 18.
    assert_eq!(GlassParams::default().resolve().margin, 18);
    let no_shadow = GlassParams {
        shadow_opacity: 0.0,
        ..GlassParams::default()
    };
    assert_eq!(no_shadow.resolve().margin, 4);
    let tiny = GlassParams {
        shadow_opacity: 0.0,
        margin_px: 0,
        ..GlassParams::default()
    };
    assert_eq!(tiny.resolve().margin, 2);
    let spill = GlassParams {
        shadow_opacity: 0.0,
        margin_px: 0,
        spill: 0.2,
        spill_dist_px: 6.0,
        ..GlassParams::default()
    };
    assert_eq!(spill.resolve().margin, 7);
    let wide = GlassParams {
        margin_px: 40,
        ..GlassParams::default()
    };
    assert_eq!(wide.resolve().margin, 40);
}

#[test]
fn draw_rect_uses_the_resolved_margin() {
    let p = GlassParams::default();
    let r = p.draw_rect([960, 540]);
    assert_eq!((r.w, r.h), (436, 196));
    // The glass itself spans x 760..1159, y 460..619.
    assert_eq!((r.x + 18, r.y + 18), (760, 460));
    let empty = GlassParams {
        size_px: [0.0, 0.0],
        ..GlassParams::default()
    };
    assert_eq!(empty.draw_rect([10, 10]).w, 0);
}

#[test]
fn scheme_mixes_the_veil() {
    let at = |scheme: f32| {
        GlassParams {
            scheme,
            ..GlassParams::default()
        }
        .resolve()
    };
    assert_eq!(at(1.0).veil_base_rgb, VEIL_LIGHT_BASE);
    assert_eq!(at(1.0).veil_slope, VEIL_LIGHT_SLOPE);
    assert_eq!(at(0.0).veil_base_rgb, VEIL_DARK_BASE);
    assert!(close(at(0.5).veil_slope, 0.515));
}

#[test]
fn size_relative_values() {
    let r = GlassParams::default().resolve();
    assert!(close(r.lens_depth_px, 38.4));
    assert!(close(r.lens_disp_px, 56.0));
    assert!(close(r.glow_width_px, 5.6));
    assert!(close(r.shadow_radius_px, 14.4));
    assert!(close(r.shadow_offset_px, 3.2));
}

#[test]
fn pack_layout_and_opacity() {
    let p = GlassParams {
        opacity: 0.25,
        ..GlassParams::default()
    };
    let rect = p.draw_rect([960, 540]);
    let data = p.pack(rect, [0.0, 0.0], [1920, 1080], rect);
    assert_eq!(data.len() * 4, GLASS_UNIFORM_BYTES as usize);
    assert_eq!(data[12..15], [200.0, 80.0, 60.0]);
    assert_eq!(data[15], 0.25);
    // light: straight up.
    assert_eq!(data[48..50], [0.0, -1.0]);
    // Opacity is clamped to 0..1.
    let over = GlassParams {
        opacity: 3.0,
        ..GlassParams::default()
    };
    assert_eq!(over.pack(rect, [0.0; 2], [1, 1], rect)[15], 1.0);
    assert_eq!(
        GlassParams::default().pack(rect, [0.0; 2], [1, 1], rect)[15],
        1.0
    );
}

#[test]
fn set_accepts_new_names_and_rejects_removed_ones() {
    let mut p = GlassParams::default();
    p.set("appearance", "0.25").unwrap();
    p.set("blur_decimation", "4").unwrap();
    p.set("opacity", "0.5").unwrap();
    assert_eq!((p.appearance, p.blur_decimation, p.opacity), (0.25, 4, 0.5));
    assert!(p.set("blur_decimation", "3").is_err());
    for removed in [
        "rim_falloff",
        "rim_intensity",
        "edge_highlight",
        "rim_strength",
        "spec_strength",
        "spec_power",
        "spec_back",
        "blur_sigma_px",
        "lens_depth_px",
        "blur_half_res",
    ] {
        let err = p.set(removed, "1").unwrap_err();
        assert_eq!(err.to_string(), format!("unknown parameter {removed}"));
    }
}
