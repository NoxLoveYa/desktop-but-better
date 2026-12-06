use super::*;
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
