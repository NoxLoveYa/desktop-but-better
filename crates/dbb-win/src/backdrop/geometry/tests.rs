use super::*;

fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
    Rect {
        left: l,
        top: t,
        right: rr,
        bottom: b,
    }
}

fn region() -> Region {
    Region {
        x: 100,
        y: 50,
        w: 400,
        h: 100,
    }
}

fn monitor() -> MonitorInfo {
    MonitorInfo {
        handle: 1,
        x: 0,
        y: 0,
        w: 2560,
        h: 1440,
        refresh_hz: 60,
    }
}

#[test]
fn the_union_holds_both_rectangles() {
    assert_eq!(r(0, 10, 5, 20).union(&r(3, 0, 9, 12)), r(0, 0, 9, 20));
    assert_eq!(r(1, 2, 3, 4).union(&r(1, 2, 3, 4)), r(1, 2, 3, 4));
}

#[test]
fn intersection_clips_and_rejects() {
    let clip = r(0, 0, 100, 50);
    assert_eq!(r(-10, -10, 20, 20).intersect(&clip), Some(r(0, 0, 20, 20)));
    assert_eq!(
        r(90, 40, 200, 200).intersect(&clip),
        Some(r(90, 40, 100, 50))
    );
    assert_eq!(r(100, 0, 200, 50).intersect(&clip), None);
    assert_eq!(r(0, 50, 10, 60).intersect(&clip), None);
    assert_eq!(r(10, 10, 10, 20).intersect(&clip), None);
}

#[test]
fn a_region_is_a_rect_of_its_size() {
    let region = Region {
        x: -10,
        y: -10,
        w: 2580,
        h: 57,
    };
    let rect = region.rect();
    assert_eq!((rect.width(), rect.height()), (2580, 57));
    assert_eq!((region.right(), region.bottom()), (2570, 47));
    assert_eq!(region.pixels(), 2580 * 57);
}

#[test]
fn covers_needs_every_edge() {
    let visible = r(0, 0, 100, 40);
    assert!(r(0, 0, 100, 40).covers(&visible));
    assert!(r(-5, -5, 300, 300).covers(&visible));
    assert!(!r(0, 0, 99, 40).covers(&visible));
    assert!(!r(1, 0, 100, 40).covers(&visible));
}

#[test]
fn the_margin_at_96_dpi_is_the_table() {
    assert_eq!(shadow_margin(96), SHADOW_MARGIN_96);
    assert_eq!(shadow_margin(0), SHADOW_MARGIN_96);
}

#[test]
fn the_margin_scales_with_dpi_and_rounds_up() {
    let m = |left, top, right, bottom| Margin {
        left,
        top,
        right,
        bottom,
    };
    assert_eq!(shadow_margin(120), m(60, 50, 60, 110));
    assert_eq!(shadow_margin(144), m(72, 60, 72, 132));
    assert_eq!(shadow_margin(192), m(96, 80, 96, 176));
    assert_eq!(shadow_margin(96), m(48, 40, 48, 88));
    // A DPI that does not divide evenly: rounded up, never down.
    let odd = shadow_margin(106);
    assert!(odd.left * 96 >= 48 * 106 && odd.bottom * 96 >= 88 * 106);
    assert!(odd.left * 96 < 48 * 106 + 96 && odd.bottom * 96 < 88 * 106 + 96);
}

#[test]
fn growing_a_rectangle_adds_the_margin_per_side() {
    let rect = r(100, 50, 300, 150);
    assert_eq!(SHADOW_MARGIN_96.grow(rect), r(52, 10, 348, 238));
    assert_eq!(Margin::ZERO.grow(rect), rect);
}

#[test]
fn without_a_margin_a_window_inside_the_region_maps_one_to_one() {
    let (src, dst) = layout_thumbnail(r(150, 60, 300, 140), Margin::ZERO, region()).unwrap();
    assert_eq!(src, r(0, 0, 150, 80));
    assert_eq!(dst, r(50, 10, 200, 90));
}

#[test]
fn the_source_is_negative_on_the_left_and_top_and_past_the_window_on_the_right_and_bottom() {
    let m = Margin {
        left: 48,
        top: 16,
        right: 48,
        bottom: 88,
    };
    let (src, dst) = layout_thumbnail(r(150, 60, 300, 140), m, region()).unwrap();
    assert_eq!(src, r(-48, -16, 198, 168));
    // The destination is the grown rectangle in mirror coordinates, same size as the source.
    assert_eq!(dst, r(2, -6, 248, 178));
    assert_eq!((src.width(), src.height()), (dst.width(), dst.height()));
}

#[test]
fn a_window_sticking_out_keeps_its_whole_rectangle_and_leaves_the_clipping_to_dwm() {
    let region = Region {
        x: 0,
        y: 0,
        w: 200,
        h: 50,
    };
    // Starts 30 px left of the region and ends 100 px below it: the destination is
    // partly negative and partly past the mirror, the source is the whole window.
    let (src, dst) = layout_thumbnail(r(-30, 10, 120, 150), Margin::ZERO, region).unwrap();
    assert_eq!(src, r(0, 0, 150, 140));
    assert_eq!(dst, r(-30, 10, 120, 150));
}

#[test]
fn only_a_shadow_in_the_region_is_enough() {
    let region = Region {
        x: 0,
        y: 0,
        w: 200,
        h: 50,
    };
    let m = Margin {
        left: 48,
        top: 16,
        right: 48,
        bottom: 88,
    };
    // The window starts 10 px below the region: its top shadow (16 px) reaches 6 rows in.
    let (src, dst) = layout_thumbnail(r(20, 60, 120, 200), m, region).unwrap();
    assert_eq!(src.top, -16);
    assert_eq!(dst.top, 44);
    // 17 px below: out of reach. A window left of the region whose right shadow (48 px)
    // reaches in, and one whose shadow stops short.
    assert!(layout_thumbnail(r(20, 67, 120, 200), m, region).is_none());
    assert!(layout_thumbnail(r(-100, 0, -40, 50), m, region).is_some());
    assert!(layout_thumbnail(r(-100, 0, -48, 50), m, region).is_none());
    // Below the window: its bottom shadow (88 px) falls into a region under it.
    let under = Region {
        x: 0,
        y: 200,
        w: 200,
        h: 50,
    };
    assert!(layout_thumbnail(r(20, 10, 120, 150), m, under).is_some());
    assert!(layout_thumbnail(r(20, 10, 120, 110), m, under).is_none());
}

#[test]
fn a_window_outside_the_region_has_no_thumbnail() {
    let region = Region {
        x: 0,
        y: 0,
        w: 200,
        h: 50,
    };
    assert!(layout_thumbnail(r(0, 50, 100, 100), Margin::ZERO, region).is_none());
    assert!(layout_thumbnail(r(-100, 0, 0, 50), Margin::ZERO, region).is_none());
}

#[test]
fn valid_part_of_a_top_bar_region() {
    // Region 2580x57 at (-10, -10): 10 px stick out left, right and above.
    let top_bar = Region {
        x: -10,
        y: -10,
        w: 2580,
        h: 57,
    };
    assert_eq!(valid_rect(top_bar, &monitor()), Some((10, 10, 2570, 57)));
    // Fully on the monitor: everything is valid.
    let inside = Region {
        x: 100,
        y: 100,
        w: 50,
        h: 20,
    };
    assert_eq!(valid_rect(inside, &monitor()), Some((0, 0, 50, 20)));
    // Fully off the monitor: nothing to repeat.
    let off = Region {
        x: -500,
        y: 0,
        w: 100,
        h: 10,
    };
    assert_eq!(valid_rect(off, &monitor()), None);
}
