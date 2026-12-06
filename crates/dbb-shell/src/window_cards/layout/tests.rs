use super::*;

fn work(w: i32, h: i32) -> Rect {
    Rect {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    }
}

fn row_limits(w: i32) -> Limits {
    Limits {
        max_w: w,
        max_h: 1000,
    }
}

#[test]
fn row_mode_keeps_the_full_size_when_it_fits() {
    let l = layout(3, Mode::Row, Limits::row(work(1920, 1040), 96), 96);
    assert!(!l.list_mode);
    assert_eq!(l.box_size, (200, 125));
    // 10 padding, three cards of 8 + 200 + 8, 8 apart.
    assert_eq!((l.panel.w, l.panel.h), (20 + 3 * 216 + 2 * 8, 20 + 171));
    assert_eq!((l.cols, l.rows, l.visible_rows), (3, 1, 1));
    let c = l.cards[1];
    assert_eq!(
        c.card,
        IRect {
            x: 10 + 224,
            y: 10,
            w: 216,
            h: 171
        }
    );
    assert_eq!(
        c.header,
        IRect {
            x: 10 + 224 + 8,
            y: 18,
            w: 200,
            h: 24
        }
    );
    assert_eq!(
        c.icon,
        IRect {
            x: 242,
            y: 18 + 4,
            w: 16,
            h: 16
        }
    );
    assert_eq!(
        c.close,
        IRect {
            x: 242 + 200 - 16,
            y: 22,
            w: 16,
            h: 16
        }
    );
    assert_eq!(
        c.thumb_box,
        IRect {
            x: 242,
            y: 18 + 24 + 6,
            w: 200,
            h: 125
        }
    );
    // The title runs from the icon and a gap to the close glyph and a gap.
    assert_eq!(c.title.x, c.icon.x + 16 + 8);
    assert_eq!(c.title.x + c.title.w + 8, c.close.x);
}

#[test]
fn row_mode_shrinks_the_box_in_steps_of_eight() {
    // 9 cards: 20 + 9 * (16 + w) + 64 must fit 1888, so w = 184 (200 and 192 are too wide).
    let l = layout(9, Mode::Row, Limits::row(work(1920, 1040), 96), 96);
    assert!(!l.list_mode);
    assert_eq!(l.box_size, (184, 115));
    assert!(l.panel.w <= 1888);
}

#[test]
fn row_mode_shrinks_down_to_140_by_88() {
    // 11 cards: 144 wide needs 1860, 140 wide needs 1816.
    let l = layout(11, Mode::Row, row_limits(1840), 96);
    assert!(!l.list_mode);
    assert_eq!(l.box_size, (140, 88));
    assert_eq!(l.panel.w, 1816);
}

#[test]
fn row_mode_falls_back_to_list_mode_below_the_minimum() {
    // 12 cards at 140 wide need 1980.
    let l = layout(12, Mode::Row, row_limits(1840), 96);
    assert!(l.list_mode);
    assert_eq!(l.box_size, (0, 0));
    assert_eq!(l.panel.w, 320 + 20);
    assert_eq!((l.cols, l.rows, l.visible_rows), (1, 12, 12));
    let c = l.cards[2];
    assert_eq!(
        c.card,
        IRect {
            x: 10,
            y: 10 + 64,
            w: 320,
            h: 32
        }
    );
    assert_eq!(c.thumb_box, IRect::default());
    assert_eq!(c.close.x + c.close.w, 10 + 320 - 8);
}

#[test]
fn list_mode_shows_twelve_rows_and_scrolls_by_whole_rows() {
    let mut l = layout(20, Mode::Row, row_limits(300), 96);
    assert!(l.list_mode);
    assert_eq!((l.rows, l.visible_rows), (20, 12));
    assert_eq!(l.cards.len(), 12);
    assert_eq!(l.panel.h, 12 * 32 + 20);
    // The width is held to the room there is.
    assert_eq!(l.panel.w, 300);
    assert_eq!(l.max_first_row(), 8);
    assert!(l.set_first_row(100));
    assert_eq!(l.first_row, 8);
    assert_eq!(l.first_index(), 8);
    assert_eq!(l.visible(), 8..20);
    assert_eq!(l.rects(8), Some(&l.cards[0]));
    assert_eq!(l.rects(7), None);
    assert!(!l.set_first_row(8));
}

#[test]
fn list_mode_is_shorter_when_the_height_is_short_or_the_list_is() {
    let few = layout(3, Mode::Row, row_limits(100), 96);
    assert!(few.list_mode);
    assert_eq!(few.visible_rows, 3);
    let short = layout(
        30,
        Mode::Row,
        Limits {
            max_w: 100,
            max_h: 200,
        },
        96,
    );
    assert_eq!(short.visible_rows, 5);
}

#[test]
fn grid_keeps_the_full_size_for_few_cards() {
    let l = layout(5, Mode::Grid, Limits::grid(work(2560, 1440)), 96);
    assert_eq!(l.box_size, (256, 160));
    assert_eq!((l.cols, l.rows, l.visible_rows), (5, 1, 1));
    // 18 padding, five cards of 10 + 256 + 10, 12 apart.
    assert_eq!(l.panel.w, 36 + 5 * 276 + 4 * 12);
    assert_eq!(l.panel.h, 36 + (20 + 28 + 8 + 160));
    assert_eq!((l.sizes.panel_radius, l.sizes.card_radius), (24, 14));
    let c = l.cards[0];
    assert_eq!(c.icon.w, 20);
    assert_eq!(c.close.w, 20);
    assert_eq!(c.thumb_box.w, 256);
}

#[test]
fn grid_wraps_into_rows_left_aligned_and_is_as_wide_as_its_first_row() {
    let l = layout(10, Mode::Grid, Limits::grid(work(1920, 1080)), 96);
    assert!(l.rows >= 2 && l.visible_rows == l.rows);
    assert_eq!(l.cards.len(), 10);
    // The last row is shorter and starts at the left.
    let last = l.cards[(l.rows - 1) * l.cols];
    assert_eq!(last.card.x, 18);
    assert_eq!(
        l.panel.w,
        36 + l.cols as i32 * l.cards[0].card.w + (l.cols as i32 - 1) * 12
    );
}

#[test]
fn grid_shrinks_to_fit_before_it_scrolls() {
    let limits = Limits::grid(work(1920, 1080));
    let l = layout(20, Mode::Grid, limits, 96);
    assert!(
        l.box_size.0 < 256 && l.box_size.0 >= 160,
        "{:?}",
        l.box_size
    );
    assert_eq!(l.box_size.0 % 8, 0);
    assert_eq!(l.box_size.1 * 16, l.box_size.0 * 10);
    assert_eq!(l.visible_rows, l.rows);
    assert!(l.panel.w <= limits.max_w && l.panel.h <= limits.max_h);
    // The next size up would not have fit.
    assert!(!grid_fits(
        &frame_of(&GRID, l.box_size.0 + 8, 96),
        20,
        limits
    ));
    assert_eq!(l.cards.len(), 20);
}

#[test]
fn grid_scrolls_by_whole_rows_at_160_by_100() {
    let limits = Limits::grid(work(1920, 1080));
    let mut l = layout(60, Mode::Grid, limits, 96);
    assert_eq!(l.box_size, (160, 100));
    assert_eq!((l.cols, l.rows, l.visible_rows), (9, 7, 4));
    assert!(l.panel.h <= limits.max_h);
    assert_eq!(l.panel.h, 36 + 4 * 156 + 3 * 12);
    assert_eq!(l.cards.len(), 36);
    assert_eq!(l.max_first_row(), 3);
    assert!(l.scroll(1));
    assert_eq!(l.first_index(), 9);
    // Scrolled to the end: the last row has 6 of 9 cards.
    assert!(l.scroll(10));
    assert_eq!(l.first_row, 3);
    assert_eq!(l.cards.len(), 9 * 3 + 6);
    assert_eq!(l.visible(), 27..60);
    assert!(!l.scroll(1));
    assert!(l.scroll(-10));
    assert_eq!(l.first_row, 0);
}

#[test]
fn dpi_144_scales_every_grid_size_by_one_and_a_half() {
    let base = layout(
        60,
        Mode::Grid,
        Limits {
            max_w: 1766,
            max_h: 864,
        },
        96,
    );
    let big = layout(
        60,
        Mode::Grid,
        Limits {
            max_w: 2649,
            max_h: 1296,
        },
        144,
    );
    let s = |v: i32| v * 3 / 2;
    assert_eq!(
        (big.cols, big.rows, big.visible_rows),
        (base.cols, base.rows, base.visible_rows)
    );
    assert_eq!(big.box_size, (s(base.box_size.0), s(base.box_size.1)));
    assert_eq!(
        (big.panel.w, big.panel.h),
        (s(base.panel.w), s(base.panel.h))
    );
    assert_eq!(big.cards.len(), base.cards.len());
    for (a, b) in base.cards.iter().zip(&big.cards) {
        for (x, y) in [
            (a.card, b.card),
            (a.header, b.header),
            (a.icon, b.icon),
            (a.title, b.title),
            (a.close, b.close),
            (a.thumb_box, b.thumb_box),
        ] {
            assert_eq!((s(x.x), s(x.y), s(x.w), s(x.h)), (y.x, y.y, y.w, y.h));
        }
    }
    assert_eq!(big.sizes.icon_px, 30);
    assert_eq!(big.sizes.big_icon_px, 96);
    assert_eq!(big.sizes.panel_radius, 36);
}

#[test]
fn dpi_144_scales_row_and_list_sizes_by_one_and_a_half() {
    let base = layout(3, Mode::Row, row_limits(1888), 96);
    let big = layout(3, Mode::Row, row_limits(2832), 144);
    assert_eq!(big.box_size.0, 300);
    // 125 * 1.5 = 187.5, rounded to the nearest pixel.
    assert_eq!(big.box_size.1, 188);
    assert_eq!(big.cards[0].card.w, 324);
    assert_eq!(big.cards[0].header.h, 36);
    assert_eq!((big.sizes.icon_px, big.sizes.close_px), (24, 24));
    assert_eq!(big.panel.w, base.panel.w * 3 / 2);
    let list = layout(30, Mode::Row, row_limits(100), 144);
    assert!(list.list_mode);
    assert_eq!(list.cards[0].card.h, 48);
    assert_eq!(list.panel.h, 12 * 48 + 30);
}

#[test]
fn the_panel_stays_within_the_limits_of_the_monitor() {
    for (w, h) in [(2560, 1440), (1920, 1080), (1366, 768)] {
        for dpi in [96, 120, 144, 192] {
            for count in 1..=120 {
                let limits = Limits::grid(work(w, h));
                let l = layout(count, Mode::Grid, limits, dpi);
                assert!(
                    l.panel.w <= w * 92 / 100,
                    "{w}x{h} dpi {dpi} n {count}: {l:?}"
                );
                assert!(l.panel.h <= h * 80 / 100, "{w}x{h} dpi {dpi} n {count}");
                assert_eq!(l.cards.len(), l.visible().len());
            }
        }
    }
}

#[test]
fn at_most_forty_cards_are_visible_on_2560_by_1440() {
    for dpi in [96, 120, 144, 192] {
        for count in 1..=200 {
            let g = layout(count, Mode::Grid, Limits::grid(work(2560, 1440)), dpi);
            assert!(
                g.cards.len() <= MAX_VISIBLE,
                "dpi {dpi} n {count}: {}",
                g.cards.len()
            );
            let r = layout(count, Mode::Row, Limits::row(work(2560, 1440), dpi), dpi);
            assert!(r.cards.len() <= MAX_VISIBLE, "row dpi {dpi} n {count}");
        }
    }
    // 40 windows all show; 41 do not.
    let l = layout(40, Mode::Grid, Limits::grid(work(2560, 1440)), 96);
    assert_eq!(l.cards.len(), 40);
    assert_eq!(l.visible_rows, l.rows);
    let l = layout(41, Mode::Grid, Limits::grid(work(2560, 1440)), 96);
    assert_eq!(l.box_size, (160, 100));
    assert!(l.cards.len() < 41 && l.visible_rows < l.rows);
}

#[test]
fn a_screen_too_small_for_one_row_still_shows_one() {
    let l = layout(
        5,
        Mode::Grid,
        Limits {
            max_w: 50,
            max_h: 50,
        },
        96,
    );
    assert_eq!((l.cols, l.visible_rows), (1, 1));
    assert_eq!(l.box_size, (160, 100));
    assert_eq!(l.cards.len(), 1);
}

#[test]
fn fit_thumb_keeps_the_aspect_and_never_upscales() {
    let b = IRect {
        x: 20,
        y: 40,
        w: 256,
        h: 160,
    };
    // Wider than the box: the width fills it, centred vertically.
    assert_eq!(
        fit_thumb((1600, 900), b),
        IRect {
            x: 20,
            y: 40 + 8,
            w: 256,
            h: 144
        }
    );
    // Taller: the height fills it, centred horizontally.
    assert_eq!(
        fit_thumb((900, 1600), b),
        IRect {
            x: 20 + (256 - 90) / 2,
            y: 40,
            w: 90,
            h: 160
        }
    );
    // Smaller than the box: as it is, centred.
    assert_eq!(
        fit_thumb((100, 50), b),
        IRect {
            x: 20 + 78,
            y: 40 + 55,
            w: 100,
            h: 50
        }
    );
    // The box's own aspect: the whole box.
    assert_eq!(fit_thumb((512, 320), b), b);
    // Nothing to show.
    assert_eq!(fit_thumb((0, 0), b).w, 0);
}
