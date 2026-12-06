use super::*;
use crate::dock::layout;
use dbb_config::Dock;

fn params() -> Params {
    Params::new(&Dock::default(), 96)
}

#[test]
fn the_ink_follows_the_scheme() {
    assert!(ink(1.0).rgb[0] < 0.2 && ink(0.0).rgb[0] > 0.9);
    assert_eq!(ink(0.5), ink(1.0));
    assert!(
        ink(1.0).shadow[0] == 1.0 && ink(0.0).shadow[0] == 0.0,
        "the shadow is the opposite of the text"
    );
}

#[test]
fn the_indicator_is_18_by_3_eight_px_under_the_icon_and_30_wide_in_front() {
    let p = params();
    let r = indicator_rect(&p, 100.0, 200.0, false);
    assert_eq!((r.w, r.h, r.x + r.w / 2.0), (18.0, 3.0, 200.0));
    // Icon bottom at glass_top + 62; 8 px gap; the bar starts at +70.
    assert_eq!(r.y, 170.0);
    let f = indicator_rect(&p, 100.0, 200.0, true);
    assert_eq!((f.w, f.x + f.w / 2.0, f.y), (30.0, 200.0, 170.0));
}

#[test]
fn the_start_glyph_is_centred_in_its_tile_and_rasterised_to_match() {
    let tile = RectF {
        x: 100.0,
        y: 40.0,
        w: 56.0,
        h: 56.0,
    };
    let g = start_glyph_rect(tile);
    assert!(
        (g.w - 33.6).abs() < 1e-3 && (g.h - 33.6).abs() < 1e-3,
        "{g:?}"
    );
    assert!(
        (g.x + g.w / 2.0 - 128.0).abs() < 1e-3 && (g.y + g.h / 2.0 - 68.0).abs() < 1e-3,
        "centred: {g:?}"
    );
    // Magnified, the tile is bigger and the glyph follows it.
    assert!(
        start_glyph_rect(RectF {
            w: 90.0,
            h: 90.0,
            ..tile
        })
        .w > g.w
    );
    assert_eq!(
        (start_glyph_px(90), start_glyph_px(56), start_glyph_px(0)),
        (54, 34, 1)
    );
}

#[test]
fn the_indicator_colour_is_orange_for_attention_opaque_in_front_dim_otherwise() {
    let i = ink(1.0);
    assert_eq!(indicator_fill(&i, false, true), Fill::Solid(ORANGE));
    assert_eq!(
        indicator_fill(&i, true, false),
        Fill::Solid([0.07, 0.07, 0.09, 1.0])
    );
    assert_eq!(
        indicator_fill(&i, false, false),
        Fill::Solid([0.07, 0.07, 0.09, RUNNING_ALPHA])
    );
}

fn styled(style: IndicatorStyle) -> Params {
    Params::new(
        &Dock {
            indicator_style: style,
            ..Dock::default()
        },
        96,
    )
}

#[test]
fn the_bar_style_is_the_default_and_the_rect_of_today() {
    assert_eq!(params().indicator_style, IndicatorStyle::Bar);
    let r = indicator_rect(&styled(IndicatorStyle::Bar), 100.0, 200.0, false);
    assert_eq!(r, indicator_rect(&params(), 100.0, 200.0, false));
    assert_eq!((r.x, r.y, r.w, r.h), (191.0, 170.0, 18.0, 3.0));
}

#[test]
fn the_dot_is_5_px_round_and_centred_where_the_bar_was() {
    let (bar, dot) = (params(), styled(IndicatorStyle::Dot));
    let (b, d) = (
        indicator_rect(&bar, 100.0, 200.0, false),
        indicator_rect(&dot, 100.0, 200.0, false),
    );
    assert_eq!((d.w, d.h), (5.0, 5.0));
    assert_eq!(
        (d.x + d.w / 2.0, d.y + d.h / 2.0),
        (b.x + b.w / 2.0, b.y + b.h / 2.0)
    );
    // Front and running apps have the same dot.
    assert_eq!(d, indicator_rect(&dot, 100.0, 200.0, true));
    // The room is the bar's: the icons do not move with the style.
    assert_eq!(
        (dot.icon_top, dot.indicator_gap, dot.indicator_h),
        (bar.icon_top, bar.indicator_gap, bar.indicator_h)
    );
    // At least 3 px on a small dock, scaled on a big one.
    let at = |dpi| {
        Params::new(
            &Dock {
                indicator_style: IndicatorStyle::Dot,
                ..Dock::default()
            },
            dpi,
        )
        .indicator_dot
    };
    assert_eq!((at(48), at(192)), (3.0, 10.0));
}

#[test]
fn the_style_none_has_no_area_and_no_quad() {
    let p = styled(IndicatorStyle::None);
    let r = indicator_rect(&p, 100.0, 200.0, true);
    assert_eq!((r.w, r.h), (0.0, 0.0));
    for style in [IndicatorStyle::Bar, IndicatorStyle::Dot] {
        assert!(
            quad_of(&styled(style), None, true, false).is_some(),
            "{style:?}"
        );
    }
    assert!(quad_of(&p, None, true, false).is_none());
    assert!(
        quad_of(&p, None, true, true).is_none(),
        "not even for attention"
    );
}

fn item(running: bool, foreground: bool, attention: bool) -> Item {
    use crate::apps::{AppId, AppInfo, WindowInfo};
    let window = WindowInfo {
        hwnd: 1,
        title: String::new(),
        monitor: String::new(),
        minimized: false,
        attention,
        foreground,
        opened: 1,
    };
    Item {
        key: "k".into(),
        target: None,
        app: Some(AppInfo {
            id: AppId::from_path(r"c:\a\one.exe").unwrap(),
            windows: if running { vec![window] } else { Vec::new() },
            foreground,
            attention,
            starting: false,
        }),
        pinned: true,
        start: false,
        name: "One".into(),
    }
}

/// The indicator quad of one running (or not) app in a dock with `p`.
fn quad_of(
    p: &Params,
    accent: Option<[f32; 3]>,
    foreground: bool,
    attention: bool,
) -> Option<QuadSpec> {
    let kinds = [layout::Kind::Icon];
    let mut frame = Frame::default();
    layout::frame_into(&mut frame, p, &kinds, &[], 100.0, 9.0);
    let slots = [Slot::Item(item(true, foreground, attention))];
    let d = Drawing {
        frame: &frame,
        slots: &slots,
        params: p,
        radius: 20.0,
        has_image: &[false],
        scheme: 1.0,
        accent,
        previous: 0,
        raised: None,
    };
    let Slot::Item(it) = &slots[0] else {
        unreachable!()
    };
    indicator_quad(&d, 0, it, &ink(1.0))
}

#[test]
fn a_dot_is_round_and_the_bar_keeps_its_rounded_ends() {
    let q = quad_of(&styled(IndicatorStyle::Dot), None, true, false).unwrap();
    assert_eq!((q.rect.w, q.radius), (5.0, 2.5));
    let q = quad_of(&params(), None, true, false).unwrap();
    assert_eq!((q.rect.w, q.rect.h, q.radius), (30.0, 3.0, 1.5));
}

#[test]
fn the_accent_fills_the_indicator_but_attention_stays_orange() {
    let i = ink(1.0);
    let accent = [0.2, 0.4, 1.0];
    assert_eq!(
        indicator_fill_with(&i, Some(accent), true, false),
        Fill::Solid([0.2, 0.4, 1.0, 1.0])
    );
    assert_eq!(
        indicator_fill_with(&i, Some(accent), false, false),
        Fill::Solid([0.2, 0.4, 1.0, RUNNING_ALPHA])
    );
    assert_eq!(
        indicator_fill_with(&i, Some(accent), false, true),
        Fill::Solid(ORANGE)
    );
    // No accent: the ink, as `indicator_fill` has always given.
    for (fg, att) in [(true, false), (false, false), (false, true)] {
        assert_eq!(
            indicator_fill_with(&i, None, fg, att),
            indicator_fill(&i, fg, att)
        );
    }
    let q = quad_of(&params(), Some(accent), false, false).unwrap();
    assert_eq!(q.fill, Fill::Solid([0.2, 0.4, 1.0, RUNNING_ALPHA]));
    let q = quad_of(&params(), Some(accent), false, true).unwrap();
    assert_eq!(q.fill, Fill::Solid(ORANGE));
}

#[test]
fn the_accent_is_used_only_when_asked_and_never_in_high_contrast() {
    use crate::glass_window::Paint;
    let accent = [0.2, 0.4, 1.0];
    let on = Dock {
        indicator_color: IndicatorColor::Accent,
        ..Dock::default()
    };
    assert_eq!(indicator_accent(&on, accent, Paint::Glass), Some(accent));
    assert_eq!(indicator_accent(&on, accent, Paint::Tint), Some(accent));
    assert_eq!(
        indicator_accent(&on, accent, Paint::HighContrast([0.0, 0.0, 0.0])),
        None,
        "high contrast keeps the ink"
    );
    assert_eq!(
        indicator_accent(&Dock::default(), accent, Paint::Glass),
        None
    );
}

#[test]
fn the_accent_resolves_default_and_rgb_and_system_is_the_default_for_now() {
    use dbb_config::AccentColor;
    let acc = |color| Accent {
        color,
        ..Accent::default()
    };
    assert_eq!(accent_rgb(&Accent::default()), DEFAULT_ACCENT);
    assert_eq!(
        DEFAULT_ACCENT,
        [0x3d as f32 / 255.0, 0x7b as f32 / 255.0, 1.0]
    );
    assert_eq!(accent_rgb(&acc(AccentColor::System)), DEFAULT_ACCENT);
    assert_eq!(
        accent_rgb(&acc(AccentColor::Rgb([255, 136, 0]))),
        [1.0, 136.0 / 255.0, 0.0]
    );
}

#[test]
fn the_label_is_centred_above_the_icon_and_kept_in_the_window() {
    let icon = RectF {
        x: 200.0,
        y: 100.0,
        w: 56.0,
        h: 56.0,
    };
    let look = label_look(&Dock::default(), 96);
    let o = label_origin(icon, [80.0, 20.0], &look, 600.0, 9.0);
    assert_eq!(o, [188.0, 76.0], "centre 228, 80 wide, 4 px above the icon");
    let left = label_origin(RectF { x: 12.0, ..icon }, [80.0, 20.0], &look, 600.0, 9.0);
    assert_eq!(left[0], 9.0);
    let right = label_origin(RectF { x: 560.0, ..icon }, [80.0, 20.0], &look, 600.0, 9.0);
    assert_eq!(right[0], 600.0 - 9.0 - 80.0);
    // A pill keeps its own padding inside the window and its bottom edge the gap above the icon.
    let pill = label_look(
        &Dock {
            label_style: LabelStyle::Pill,
            ..Dock::default()
        },
        96,
    );
    assert_eq!(
        label_origin(RectF { x: 12.0, ..icon }, [80.0, 20.0], &pill, 600.0, 9.0)[0],
        9.0 + 6.0
    );
    assert_eq!(
        label_origin(icon, [80.0, 20.0], &pill, 600.0, 9.0)[1],
        100.0 - 4.0 - 2.0 - 20.0
    );
}

fn dock(f: impl FnOnce(&mut Dock)) -> Dock {
    let mut d = Dock::default();
    f(&mut d);
    d
}

#[test]
fn the_label_style_scales_with_the_monitor() {
    let d = Dock::default();
    assert_eq!(label_look(&d, 96).style.px, 13);
    assert_eq!(label_look(&d, 192).style.px, 26);
    // `ui.scale` 0.75 and below: 13 px would be 10 or less, the floor is 11.
    assert_eq!(
        [label_look(&d, 72).style.px, label_look(&d, 48).style.px],
        [11, 11]
    );
    // The defaults are the look the label always had: regular, shadowed, plain, 4 px above the icon.
    let l = label_look(&d, 96);
    assert_eq!(
        (l.style.weight, l.pill, l.pad, l.gap),
        (Weight::Regular, false, [0.0, 0.0], 4.0)
    );
    assert_eq!(
        l.style.shadow,
        Some(Shadow {
            offset: [0, 1],
            blur: 3
        })
    );
    // The zone above the icons holds the label of the real height, floor included.
    let small = label_look(&d, 72);
    assert!(label_zone_min(&small) >= label_size("Ag", small.style).unwrap()[1] as i32);
}

#[test]
fn the_label_settings_map_to_the_look() {
    let l = label_look(
        &dock(|d| {
            d.label_weight = LabelWeight::Bold;
            d.label_px = 20;
            d.label_shadow = false;
            d.label_style = LabelStyle::Pill;
            d.label_offset_px = 10;
        }),
        96,
    );
    assert_eq!(
        (l.style.px, l.style.weight, l.style.shadow),
        (20, Weight::Bold, None)
    );
    assert!(l.pill);
    assert_eq!((l.pad, l.gap), ([6.0, 2.0], 10.0));
    assert_eq!(
        label_look(&dock(|d| d.label_weight = LabelWeight::Semibold), 96)
            .style
            .weight,
        Weight::Semibold
    );
    // The gap scales with the dock like the text.
    assert_eq!(label_look(&dock(|d| d.label_offset_px = 10), 192).gap, 20.0);
}

#[test]
fn a_bigger_label_needs_more_room_above_the_icons() {
    let plain = label_zone_min(&label_look(&Dock::default(), 96));
    let big = label_zone_min(&label_look(&dock(|d| d.label_px = 24), 96));
    let far = label_zone_min(&label_look(&dock(|d| d.label_offset_px = 20), 96));
    let pill = label_zone_min(&label_look(&dock(|d| d.label_style = LabelStyle::Pill), 96));
    assert!(
        big > plain && far == plain + 16 && pill == plain + 4,
        "{plain} {big} {far} {pill}"
    );
}

#[test]
fn the_pill_is_the_text_plus_its_padding() {
    let r = pill_rect([100.0, 50.0], [80.0, 20.0], [6.0, 2.0]);
    assert_eq!((r.x, r.y, r.w, r.h), (94.0, 48.0, 92.0, 24.0));
    assert_eq!(LABEL_PIECE, 1, "piece 0 is the dock's strip");
}

/// GDI is there on every Windows machine that builds this.
#[test]
fn a_label_is_measured() {
    let style = label_look(&Dock::default(), 96).style;
    let s = label_size("Notepad", style).unwrap();
    assert!(s[0] > 20.0 && s[1] > 8.0);
    assert!(label_size("", style).is_none());
    // Bold text is wider than regular.
    let bold = label_look(&dock(|d| d.label_weight = LabelWeight::Bold), 96).style;
    assert!(label_size("Notepad", bold).unwrap()[0] >= s[0]);
}
