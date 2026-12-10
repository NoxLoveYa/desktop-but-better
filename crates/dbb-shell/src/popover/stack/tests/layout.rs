use super::super::layout::{columns, Footer, Hit, Layout, MAX_ITEMS};
use crate::menu::style::{self, px};

const FOOTER: Footer = Footer {
    link: 100,
    more: 50,
};

#[test]
fn columns_and_rows_for_every_count_at_both_scales() {
    for dpi in [96, 144] {
        for (n, cols, rows) in [
            (0, 0, 0),
            (1, 1, 1),
            (5, 5, 1),
            (6, 5, 2),
            (20, 5, 4),
            (60, 5, 12),
        ] {
            let l = Layout::new(dpi, n, Some(FOOTER));
            assert_eq!(
                (l.cols, l.rows, l.cells.len()),
                (cols, rows, n),
                "n={n} dpi={dpi}"
            );
            assert_eq!(columns(n), cols);
            let (cw, ch) = (px(88, dpi), px(104, dpi));
            for (i, c) in l.cells.iter().enumerate() {
                assert_eq!((c.w, c.h), (cw, ch));
                assert_eq!(c.x, l.cells[i % 5].x, "column of {i}");
                assert_eq!(c.y, l.cells[0].y + (i / 5) as i32 * ch, "row of {i}");
                assert!(c.x >= 0 && c.x + c.w <= l.w, "cell {i} inside the width");
            }
            assert_eq!(
                l.sep_bottom.y,
                l.sep_top.y + l.sep_top.h + rows as i32 * ch + l.body.h
            );
            assert_eq!(l.h, l.footer.y + l.footer.h + px(style::PAD, dpi));
        }
    }
}

#[test]
fn sizes_of_twenty_items() {
    let l = Layout::new(96, 20, Some(FOOTER));
    // 6 + 28 + 11 + 4 rows of 104 + 11 + 28 + 6, and 5 columns of 88 between two paddings of 6.
    assert_eq!((l.w, l.h), (452, 506));
    let l = Layout::new(144, 20, Some(FOOTER));
    assert_eq!((l.w, l.h), (678, 760));
}

#[test]
fn few_items_get_the_minimum_width_and_a_centred_grid() {
    let l = Layout::new(96, 1, Some(FOOTER));
    assert_eq!(l.w, 280);
    let c = l.cells[0];
    assert_eq!(
        c.x - 6,
        280 - 6 - (c.x + c.w),
        "centred between the paddings"
    );
}

#[test]
fn the_most_items_are_sixty() {
    let l = Layout::new(96, 500, Some(FOOTER));
    assert_eq!(l.cells.len(), MAX_ITEMS);
    assert_eq!(l.rows, 12);
}

#[test]
fn an_empty_folder_has_a_body_and_a_footer() {
    let l = Layout::new(96, 0, Some(FOOTER));
    assert!(l.has_footer);
    assert_eq!(l.body.h, 64);
    assert_eq!(l.footer.y, l.body.y + l.body.h + l.sep_bottom.h);
}

#[test]
fn a_missing_folder_has_no_footer() {
    let l = Layout::new(96, 0, None);
    assert!(!l.has_footer);
    // 6 + 28 + 11 + 64 + 6
    assert_eq!(l.h, 115);
    assert_eq!(l.footer.h, 0);
    assert_eq!(l.sep_bottom.h, 0);
    let [x, y] = l.link.centre();
    assert_eq!(l.hit(x as i32, y as i32), None);
}

#[test]
fn footer_link_left_and_more_at_the_right_end() {
    let l = Layout::new(96, 6, Some(FOOTER));
    let inset = px(style::ROW_PAD_X, 96);
    assert_eq!(l.link.x, l.footer.x);
    assert_eq!(l.link.w, FOOTER.link + 2 * inset);
    assert_eq!(l.more.x + l.more.w, l.footer.x + l.footer.w - inset);
    assert!(l.link.x + l.link.w <= l.more.x, "no overlap");
}

#[test]
fn a_wide_footer_widens_the_popover() {
    let l = Layout::new(
        96,
        1,
        Some(Footer {
            link: 200,
            more: 100,
        }),
    );
    assert!(l.w > 280);
    assert!(l.link.x + l.link.w <= l.more.x);
}

#[test]
fn hit_test() {
    let l = Layout::new(96, 7, Some(FOOTER));
    for (i, c) in l.cells.iter().enumerate() {
        let [x, y] = c.centre();
        assert_eq!(l.hit(x as i32, y as i32), Some(Hit::Item(i)));
        assert_eq!(l.hit(c.x, c.y), Some(Hit::Item(i)), "top-left corner");
        assert_eq!(
            l.hit(c.x + c.w - 1, c.y + c.h - 1),
            Some(Hit::Item(i)),
            "last pixel"
        );
    }
    let [x, y] = l.link.centre();
    assert_eq!(l.hit(x as i32, y as i32), Some(Hit::Footer));
    // The header, the room right of the last cell of the second row, and the "more" text are nothing.
    assert_eq!(l.hit(l.header.x + 4, l.header.y + 4), None);
    let last = l.cells[6];
    assert_eq!(l.hit(last.x + 2 * last.w, last.y + 4), None);
    assert_eq!(l.hit(l.more.x + 1, l.more.y + 1), None);
    assert_eq!(l.hit(-1, -1), None);
}

#[test]
fn thumbnail_and_name_boxes_sit_in_their_cell() {
    for dpi in [96, 144] {
        let l = Layout::new(dpi, 3, Some(FOOTER));
        for i in 0..3 {
            let (c, t, n) = (l.cells[i], l.thumb(i), l.name(i));
            assert_eq!((t.w, t.h), (px(64, dpi), px(64, dpi)));
            assert_eq!(t.x - c.x, c.x + c.w - (t.x + t.w), "centred");
            assert!(n.y >= t.y + t.h, "name under the thumbnail");
            assert!(n.y + n.h <= c.y + c.h && n.x >= c.x && n.x + n.w <= c.x + c.w);
            assert!(n.h > 0);
        }
    }
}
