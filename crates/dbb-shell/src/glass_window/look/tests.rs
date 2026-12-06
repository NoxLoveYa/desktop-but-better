use super::*;

fn look() -> Look {
    Look::default()
}

fn draw_rect(p: &GlassParams, s: Snapped) -> dbb_glass::Rect {
    dbb_glass::GlassItem {
        centre: s.centre(),
        params: p.clone(),
    }
    .draw_rect()
}

fn inside(r: dbb_glass::Rect, window: [u32; 2]) -> bool {
    r.x >= 0
        && r.y >= 0
        && r.x + r.w as i32 <= window[0] as i32
        && r.y + r.h as i32 <= window[1] as i32
}

#[test]
fn snapping_keeps_the_glass_edges_on_the_piece_for_even_and_odd_sizes() {
    for (w, h) in [(220, 32), (221, 32), (180, 33), (181, 31)] {
        let s = Snapped {
            left: 7,
            top: 5,
            w,
            h,
        };
        let p = overlay_params(&look(), [w as f32, h as f32], 16.0, 96, 4).expect("fits");
        let r = draw_rect(&p, s);
        let m = p.resolve().margin as i32;
        assert_eq!((r.x + m, r.y + m), (s.left, s.top), "{w}x{h}");
        assert_eq!((r.w as i32 - 2 * m, r.h as i32 - 2 * m), (w, h), "{w}x{h}");
    }
}

#[test]
fn snapping_rounds_a_fractional_rect_to_whole_pixels() {
    let s = Snapped::of(RectF {
        x: 5.6,
        y: 4.4,
        w: 100.4,
        h: 31.6,
    });
    assert_eq!(
        s,
        Snapped {
            left: 6,
            top: 4,
            w: 100,
            h: 32
        }
    );
    assert_eq!(
        Snapped::of(RectF {
            x: f32::NAN,
            y: 0.0,
            w: -3.0,
            h: 2.0
        }),
        Snapped {
            left: 0,
            top: 0,
            w: 0,
            h: 2
        }
    );
}

#[test]
fn room_is_the_smallest_distance_to_a_window_edge() {
    let s = Snapped {
        left: 6,
        top: 5,
        w: 100,
        h: 32,
    };
    assert_eq!(s.room([112, 41]), 4); // 41 - 37 below, 6 left, 6 right, 5 above
    assert_eq!(s.room([111, 100]), 5);
    assert!(
        Snapped {
            left: -1,
            top: 0,
            w: 10,
            h: 10
        }
        .room([100, 100])
            < 0
    );
}

/// The top bar at every common scale: the islands' 4 px film (scaled) is exactly what the default look needs, so
/// the overlay draws whole, and its draw rect is inside the window.
#[test]
fn a_top_bar_island_fits_its_window_at_every_scale() {
    for dpi in [96u32, 120, 144, 168, 192, 240, 288] {
        let strip = crate::bar::scale(37, dpi);
        let top = crate::bar::scale(5, dpi).min(strip);
        let h = strip - top;
        let window = [2560u32, (strip + crate::bar::scale(4, dpi)) as u32];
        let s = Snapped {
            left: crate::bar::scale(6, dpi),
            top,
            w: 600,
            h,
        };
        let p = overlay_params(
            &look(),
            [s.w as f32, s.h as f32],
            (h / 2) as f32,
            dpi,
            s.room(window),
        )
        .unwrap_or_else(|| panic!("dpi {dpi}: no overlay"));
        assert!(
            inside(draw_rect(&p, s), window),
            "dpi {dpi}: {:?}",
            draw_rect(&p, s)
        );
        assert!(p.shadow_opacity > 0.0, "dpi {dpi}: the film is kept");
    }
}

/// The dock window reaches only `bottom_gap` (6 px) below the glass, less than the 9 px the shadow wants: the
/// shadow shrinks to the room instead of the glass being refused.
#[test]
fn the_dock_shadow_shrinks_to_the_thin_film_below_it() {
    let (w, h) = (700i32, 79i32);
    let window = [(w + 18) as u32, (79 + 9 + 6) as u32];
    let s = Snapped {
        left: 9,
        top: 9,
        w,
        h,
    };
    assert_eq!(s.room(window), 6);
    let full = overlay_params(&look(), [w as f32, h as f32], 30.0, 96, 9).expect("9 px room");
    assert_eq!(full.resolve().margin, 9);
    let p = overlay_params(&look(), [w as f32, h as f32], 30.0, 96, 6).expect("fits in 6 px");
    assert!(p.resolve().margin <= 6 && p.shadow_opacity > 0.0);
    assert!(inside(draw_rect(&p, s), window));
    assert!(p.shadow_radius_rel < full.shadow_radius_rel);
}

#[test]
fn a_flat_panel_has_a_body_and_no_edge_and_fits_where_a_glass_edge_does_not() {
    let size = [1920.0, 37.0];
    let flat = flat_glass_params(&look(), size, 0.0, 96, 2).expect("fits in 2 px");
    assert_eq!(
        (
            flat.rim_peak,
            flat.glow_top,
            flat.glow_bottom,
            flat.edge_dark,
            flat.shadow_opacity
        ),
        (0.0, 0.0, 0.0, 0.0, 0.0)
    );
    assert_eq!(
        (
            flat.lens_disp_rel,
            flat.lens_height_px,
            flat.chroma_max,
            flat.dispersion
        ),
        (0.0, 0.0, 0.0, 0.0)
    );
    assert_eq!(flat.resolve().margin, 2);
    // The body is the glass's: same blur, veil and opacity as the normal glass of the same size.
    let normal = glass_params(&look(), size, 0.0, 96, 40).expect("fits");
    assert_eq!(
        (flat.opacity, flat.appearance, flat.scheme, flat.size_px),
        (
            normal.opacity,
            normal.appearance,
            normal.scheme,
            normal.size_px
        )
    );
    // A normal glass with its shadow and dark line needs more than the flat panel's 2 px.
    assert!(normal.resolve().margin > 2);
    assert!(
        flat_glass_params(&look(), size, 0.0, 96, 1).is_none(),
        "less than the minimum margin is refused"
    );
}

#[test]
fn the_overlay_degrades_in_order_and_refuses_below_two_pixels() {
    let size = [300.0, 40.0];
    // Room 2: the shadow (4.4 px of reach) shrinks to it, the dark line (2 px) stays.
    let p = overlay_params(&look(), size, 20.0, 96, 2).expect("2 px");
    assert!(p.edge_dark > 0.0 && p.shadow_opacity > 0.0 && p.resolve().margin <= 2);
    // Room 1 or less: nothing fits, not even the dark line.
    assert!(overlay_params(&look(), size, 20.0, 96, 1).is_none());
    assert!(overlay_params(&look(), size, 20.0, 96, -3).is_none());
    // An empty piece has no overlay.
    assert!(overlay_params(&look(), [0.0, 40.0], 0.0, 96, 10).is_none());
    assert!(overlay_params(&look(), [f32::NAN, 40.0], 0.0, 96, 10).is_none());
}

#[test]
fn the_default_blur_and_refraction_leave_the_glass_parameters_as_they_were() {
    let d = GlassParams::default();
    let p = base_params(&look(), [300.0, 40.0], 20.0, 96);
    assert_eq!(
        (p.blur_scale, p.lens_disp_rel),
        (d.blur_scale, d.lens_disp_rel)
    );
    assert_eq!((p.blur_scale, p.lens_disp_rel), (1.0, 0.35));
}

#[test]
fn blur_scales_the_blur_and_refraction_the_lens_and_nothing_else_moves() {
    let size = [300.0, 40.0];
    let base = base_params(&look(), size, 20.0, 96);
    let soft = base_params(
        &Look {
            blur: 0.5,
            ..look()
        },
        size,
        20.0,
        96,
    );
    assert_eq!(
        (soft.blur_scale, soft.lens_disp_rel),
        (0.5, base.lens_disp_rel)
    );
    let bent = base_params(
        &Look {
            refraction: 2.0,
            ..look()
        },
        size,
        20.0,
        96,
    );
    assert_eq!(bent.lens_disp_rel, 2.0 * base.lens_disp_rel);
    assert_eq!(bent.blur_scale, base.blur_scale);
    // Everything else is the same: put the two keys back and the parameters are equal.
    let back = GlassParams {
        blur_scale: base.blur_scale,
        lens_disp_rel: base.lens_disp_rel,
        ..base_params(
            &Look {
                blur: 0.5,
                refraction: 2.0,
                ..look()
            },
            size,
            20.0,
            96,
        )
    };
    assert_eq!(format!("{back:?}"), format!("{base:?}"));
    // No blur at all, and a negative value is no value.
    for blur in [0.0, -1.0] {
        let p = base_params(&Look { blur, ..look() }, size, 20.0, 96);
        assert_eq!(p.blur_scale, 0.0);
    }
}

#[test]
fn a_flat_panel_has_no_lens_whatever_the_refraction() {
    let l = Look {
        refraction: 2.0,
        blur: 0.5,
        ..look()
    };
    let flat = flat_glass_params(&l, [1920.0, 37.0], 0.0, 96, 2).expect("fits");
    assert_eq!(
        (flat.lens_disp_rel, flat.lens_height_px, flat.blur_scale),
        (0.0, 0.0, 0.5),
        "the body keeps its blur"
    );
    let full = glass_params(&l, [300.0, 40.0], 20.0, 96, 40).expect("fits");
    assert_eq!(full.lens_disp_rel, 0.7);
}

#[test]
fn the_sprite_follows_the_blur() {
    // Option B's DWM blur is the floor, so the extra blur shows only where the glass asks for more than it: frosted.
    let frosted = |blur| Look {
        appearance: 1.0,
        blur,
        ..look()
    };
    // A big piece: the blur is a fraction of its size.
    let big = [1200.0, 1200.0];
    let extra = |blur| sprite_look(&frosted(blur), big, 20.0, 96).extra_sigma_px;
    assert!(
        extra(2.0) > extra(1.0) && extra(1.0) > 0.0,
        "{} {}",
        extra(2.0),
        extra(1.0)
    );
    assert!(extra(1.0) > extra(0.5));
    assert_eq!(
        format!("{:?}", sprite_look(&frosted(1.0), [300.0, 40.0], 20.0, 96)),
        format!(
            "{:?}",
            sprite_look(
                &Look {
                    appearance: 1.0,
                    ..look()
                },
                [300.0, 40.0],
                20.0,
                96
            )
        )
    );
}

#[test]
fn hairlines_follow_the_dpi_rule_with_a_floor() {
    let at = |dpi| base_params(&look(), [100.0, 32.0], 16.0, dpi);
    // 100 %: half the 2x values, floored at 0.7 px.
    assert!((at(96).rim_width_px - 0.8).abs() < 1e-5);
    assert!((at(96).dark_width_px - 0.7).abs() < 1e-5);
    assert!((at(96).dark_offset_px - 0.25).abs() < 1e-5);
    // 200 %: the measured values.
    assert!((at(192).rim_width_px - 1.6).abs() < 1e-5);
    assert!((at(192).dark_width_px - 1.0).abs() < 1e-5);
}

#[test]
fn the_shadow_is_weaker_on_the_light_scheme() {
    let dark = base_params(
        &Look {
            scheme: 0.0,
            ..look()
        },
        [100.0, 32.0],
        16.0,
        96,
    );
    let light = base_params(
        &Look {
            scheme: 1.0,
            ..look()
        },
        [100.0, 32.0],
        16.0,
        96,
    );
    assert!((dark.shadow_opacity - 0.05).abs() < 1e-6);
    assert!((light.shadow_opacity - 0.0325).abs() < 1e-6);
    assert!(light.scheme > dark.scheme);
}

#[test]
fn high_contrast_is_a_plain_opaque_panel_with_a_dark_edge() {
    let hc = Look {
        paint: Paint::HighContrast([0.0, 0.0, 0.0]),
        opacity: 0.4,
        ..look()
    };
    let p = overlay_params(&hc, [300.0, 40.0], 20.0, 96, 4).expect("fits");
    assert_eq!(
        (p.shadow_opacity, p.rim_peak, p.glow_top, p.glow_bottom),
        (0.0, 0.0, 0.0, 0.0)
    );
    assert_eq!(p.edge_dark, 1.0);
    let s = sprite_look(&hc, [300.0, 40.0], 20.0, 96);
    assert_eq!((s.opacity, s.fallback), (1.0, [0.0, 0.0, 0.0, 1.0]));
}

#[test]
fn a_tint_sprite_is_fully_opaque_whatever_the_glass_opacity() {
    let faint = Look {
        opacity: 0.3,
        paint: Paint::Tint,
        ..look()
    };
    let s = sprite_look(&faint, [300.0, 40.0], 20.0, 96);
    assert_eq!((s.opacity, s.fallback[3]), (1.0, 1.0));
    let glass = sprite_look(
        &Look {
            opacity: 0.3,
            ..look()
        },
        [300.0, 40.0],
        20.0,
        96,
    );
    assert!(
        (glass.opacity - 0.3).abs() < 1e-6,
        "the glass keeps its opacity"
    );
}

#[test]
fn the_scheme_moves_the_sprite_veil_and_the_overlay_together() {
    let dark = Look {
        scheme: 0.0,
        ..look()
    };
    let a = sprite_look(&dark, [300.0, 40.0], 20.0, 96);
    let b = sprite_look(&look(), [300.0, 40.0], 20.0, 96);
    assert!(a.veil.base[0] < b.veil.base[0]);
    let pa = overlay_params(&dark, [300.0, 40.0], 20.0, 96, 4).unwrap();
    let pb = overlay_params(&look(), [300.0, 40.0], 20.0, 96, 4).unwrap();
    assert!(pa.resolve().overlay_body < pb.resolve().overlay_body);
    assert!(pa.overlay && pb.overlay);
}

/// The shell and the settings preview share one mapping (`dbb_glass::look::base_params`): the shell's `Look` gives the
/// same glass as the shared one for the defaults and for each key.
#[test]
fn the_shell_look_maps_through_the_shared_settings_mapping() {
    let shared = |l: &Look| {
        dbb_glass::look::base_params(
            &dbb_glass::look::SettingsLook {
                appearance: l.appearance,
                scheme: l.scheme,
                opacity: l.opacity,
                edge_dark: l.edge_dark,
                blur: l.blur,
                refraction: l.refraction,
                high_contrast: matches!(l.paint, Paint::HighContrast(_)),
            },
            [300.0, 40.0],
            20.0,
            96,
        )
    };
    let looks = [
        look(),
        Look {
            appearance: 0.1,
            ..look()
        },
        Look {
            scheme: 0.0,
            ..look()
        },
        Look {
            opacity: 0.3,
            ..look()
        },
        Look {
            edge_dark: 0.9,
            ..look()
        },
        Look {
            blur: 0.4,
            ..look()
        },
        Look {
            refraction: 1.7,
            ..look()
        },
        Look {
            paint: Paint::HighContrast([1.0, 1.0, 1.0]),
            ..look()
        },
    ];
    for l in looks {
        assert_eq!(
            format!("{:?}", base_params(&l, [300.0, 40.0], 20.0, 96)),
            format!("{:?}", shared(&l)),
            "{l:?}"
        );
    }
}
