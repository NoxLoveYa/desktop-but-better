use super::*;

/// The original design numbers (padding 12); the shipped default padding is 18 since 2026-12-05.
fn dock() -> Dock {
    Dock {
        padding_px: 12,
        ..Dock::default()
    }
}

fn icons(n: usize) -> Vec<Kind> {
    vec![Kind::Icon; n]
}

#[test]
fn the_strip_is_the_glass_plus_the_gap() {
    assert_eq!(strip_thickness(&dock(), 96), 85);
    assert_eq!(strip_thickness(&dock(), 144), 128); // 127.5
}

#[test]
fn every_dock_has_the_strip_and_window_of_its_own_monitor() {
    // `dock.monitor = all`: two monitors with another scale, each dock sized and centred for its own.
    let d = dock();
    let (thin, thick) = (
        strip_thickness(&d, crate::bar::ui_dpi(96, d.scale)),
        strip_thickness(&d, crate::bar::ui_dpi(144, d.scale)),
    );
    assert!(thick > thin, "{thin} {thick}");
    let a = Rect {
        left: 0,
        top: 1440 - thin,
        right: 2560,
        bottom: 1440,
    };
    let b = Rect {
        left: -1920,
        top: 1080 - thick,
        right: 0,
        bottom: 1080,
    };
    let (wa, wb) = (
        window_rect(a, &metrics(&d, crate::bar::ui_dpi(96, d.scale), 6)),
        window_rect(b, &metrics(&d, crate::bar::ui_dpi(144, d.scale), 6)),
    );
    assert_eq!(
        (wa.bottom, wb.bottom),
        (1440, 1080),
        "each window ends at the bottom of its own strip"
    );
    // Centred on its own monitor, give or take the pixel of an odd difference.
    assert!((wa.left + wa.right - 2560).abs() <= 1 && (wb.left + wb.right + 1920).abs() <= 1);
    assert!(
        wb.width() > wa.width(),
        "the denser monitor gets bigger icons"
    );
}

#[test]
fn the_glass_is_sized_by_padding_icons_and_gaps() {
    let m = metrics(&dock(), 96, 6);
    assert_eq!(m.glass_w, 2 * 12 + 6 * 56 + 5 * 8);
    assert_eq!((m.glass_h, m.bottom_gap, m.margin), (79, 6, 9));
}

#[test]
fn the_window_is_centred_and_ends_at_the_strip_bottom() {
    let m = metrics(&dock(), 96, 6);
    let strip = Rect {
        left: -2560,
        top: 1307,
        right: 0,
        bottom: 1392,
    };
    let w = window_rect(strip, &m);
    assert_eq!(
        w.bottom, 1392,
        "the film below the glass stops at the strip"
    );
    assert_eq!(w.left + w.right, -2560, "centred on the monitor");
    assert_eq!(w.width(), m.glass_w + 18);
    // The glass sits 6 px above the strip's bottom edge.
    let g = piece(&m);
    assert_eq!(w.top + g.rect.bottom, 1392 - 6);
}

#[test]
fn a_large_bottom_gap_keeps_the_film_inside_the_gap() {
    let d = Dock {
        bottom_gap_px: 20,
        ..dock()
    };
    let m = metrics(&d, 96, 6);
    let strip = Rect {
        left: 0,
        top: 1300,
        right: 2560,
        bottom: 1440,
    };
    let w = window_rect(strip, &m);
    assert_eq!(w.bottom, 1440 - 20 + 9);
    assert_eq!(w.height(), m.glass_h + 18);
}

#[test]
fn seven_icons_at_100_percent() {
    let g = geometry(&dock(), 96, &icons(7), 2542.0);
    assert_eq!(g.effect, HoverEffect::Magnify);
    assert_eq!(g.scale, 1.6);
    assert_eq!(g.rest_w, 464.0);
    assert!(g.max_w > 530.0 && g.max_w < 620.0, "{}", g.max_w);
    assert_eq!(g.bound_w % 2, 0);
    assert!(g.bound_w as f32 >= g.max_w + 4.0);
    assert_eq!(g.metrics.window_w, g.bound_w + 18);
    assert_eq!(g.metrics.glass_w, 464);
}

#[test]
fn the_window_has_room_above_for_the_biggest_icon_the_bounce_and_the_label() {
    let g = geometry(&dock(), 96, &icons(7), 2542.0);
    let m = &g.metrics;
    // 56 * 1.6 = 89.6 px icon over a 62 px bottom edge: 28 px above the glass; bounce 22; label zone 26; film 9.
    assert_eq!(m.head, 9 + 28 + 22 + 26);
    let strip = Rect {
        left: 0,
        top: 1355,
        right: 2560,
        bottom: 1440,
    };
    let w = window_rect(strip, m);
    assert_eq!(w.bottom, 1440);
    assert_eq!(
        w.top + m.head + m.glass_h,
        1440 - 6,
        "the glass keeps its place on the strip"
    );
    assert!(w.left >= 0 && w.right <= 2560);
}

#[test]
fn other_effects_need_no_width_and_little_height() {
    for effect in [HoverEffect::Lift, HoverEffect::Grow, HoverEffect::None] {
        let g = geometry(
            &Dock {
                hover_effect: effect,
                ..dock()
            },
            96,
            &icons(7),
            2542.0,
        );
        assert_eq!(
            g.bound_w, 468,
            "the glass never gets wider than at rest (+4, even)"
        );
        assert_eq!(
            g.metrics.head,
            9 + 22 + 26,
            "{effect:?}: nothing rises over the glass"
        );
    }
}

#[test]
fn a_narrow_monitor_clamps_everything_to_the_room() {
    let d = dock();
    let g = geometry(&d, 96, &icons(7), 500.0);
    assert!(
        g.max_w <= 500.0 && g.bound_w as f32 <= 504.0,
        "magnified glass fits: {} {}",
        g.max_w,
        g.bound_w
    );
    assert!(g.scale < 1.6 && g.scale >= 1.1);
    // No room even for the smallest magnification: none.
    let g = geometry(&d, 96, &icons(7), 470.0);
    assert_eq!((g.effect, g.scale), (HoverEffect::None, 1.0));
    // Not even room at rest: smaller icons.
    let g = geometry(&d, 96, &icons(12), 600.0);
    assert!(g.params.icon < 56.0 && g.rest_w <= 600.0);
}

#[test]
fn the_radius_at_the_default_fraction_is_what_the_dock_always_had() {
    for h in 16..=256 {
        assert_eq!(corner_radius(h, 0.375), (h * 3 + 4) / 8, "glass height {h}");
    }
    assert_eq!(Dock::default().corner_radius, 0.375);
    assert_eq!(metrics(&dock(), 96, 6).radius, 30);
}

#[test]
fn the_corner_radius_is_a_fraction_of_the_glass_height_kept_in_range() {
    // 79 px glass: 0.25 gives 20, 0.5 gives 40 (39.5 rounds up), the default 30.
    let r = |f| {
        metrics(
            &Dock {
                corner_radius: f,
                ..dock()
            },
            96,
            6,
        )
        .radius
    };
    assert_eq!((r(0.25), r(0.375), r(0.5)), (20, 30, 40));
    // Out of range or not a number: the nearest end, or today's.
    assert_eq!((r(0.0), r(9.0), r(f32::NAN)), (20, 40, 30));
    // Only the radius moves: the sizes and the window are the same.
    let (a, b) = (
        metrics(&dock(), 96, 6),
        metrics(
            &Dock {
                corner_radius: 0.5,
                ..dock()
            },
            96,
            6,
        ),
    );
    assert_eq!(
        Metrics {
            radius: a.radius,
            ..b
        },
        a
    );
    // The geometry carries it to the piece the window draws.
    let g = |f| {
        geometry(
            &Dock {
                corner_radius: f,
                ..dock()
            },
            96,
            &icons(7),
            2542.0,
        )
    };
    assert_eq!(piece(&g(0.5).metrics).radius, 40);
    assert_eq!(
        (g(0.25).max_w, g(0.25).metrics.head),
        (g(0.5).max_w, g(0.5).metrics.head)
    );
}

#[test]
fn the_spread_is_the_magnify_radius_in_pitches() {
    let g = |spread| {
        geometry(
            &Dock {
                magnify_spread: spread,
                ..dock()
            },
            96,
            &icons(7),
            2542.0,
        )
    };
    // 2.5 is the curve of today.
    assert_eq!(g(2.5), geometry(&dock(), 96, &icons(7), 2542.0));
    // A wider spread lifts more neighbours: a wider glass, so a wider window; a narrower one, a narrower glass.
    let (narrow, today, wide) = (g(1.5), g(2.5), g(4.0));
    assert!(narrow.max_w < today.max_w && today.max_w < wide.max_w);
    assert!(narrow.bound_w < today.bound_w && today.bound_w < wide.bound_w);
    // Nothing else changes: the glass at rest, the scale and the height of the window.
    for s in [&narrow, &wide] {
        assert_eq!(
            (s.rest_w, s.scale, s.effect, s.metrics.head),
            (today.rest_w, today.scale, today.effect, today.metrics.head)
        );
    }
    // The widest state still fits the monitor.
    let tight = geometry(
        &Dock {
            magnify_spread: 4.0,
            ..dock()
        },
        96,
        &icons(7),
        560.0,
    );
    assert!(tight.max_w <= 560.0);
}

#[test]
fn the_scale_follows_the_monitor() {
    let g = geometry(&dock(), 144, &icons(7), 5000.0);
    assert_eq!(g.params.icon, 84.0);
    assert_eq!(g.rest_w, 24.0 * 1.5 + 7.0 * 84.0 + 6.0 * 12.0);
}
