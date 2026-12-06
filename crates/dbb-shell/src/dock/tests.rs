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
fn the_scale_follows_the_monitor() {
    let g = geometry(&dock(), 144, &icons(7), 5000.0);
    assert_eq!(g.params.icon, 84.0);
    assert_eq!(g.rest_w, 24.0 * 1.5 + 7.0 * 84.0 + 6.0 * 12.0);
}
