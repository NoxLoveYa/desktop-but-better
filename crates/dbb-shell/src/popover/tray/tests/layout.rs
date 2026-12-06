use super::*;

#[test]
fn the_grid_has_six_columns_up_to_eighteen_icons_then_eight() {
    assert_eq!(
        [
            columns(0),
            columns(1),
            columns(4),
            columns(6),
            columns(7),
            columns(18)
        ],
        [1, 1, 4, 6, 6, 6]
    );
    assert_eq!([columns(19), columns(30), columns(64)], [8, 8, 8]);
    let l = Layout::new(96, 20, 100);
    assert_eq!((l.cols, l.cells.len()), (8, 20));
    assert_eq!(
        l.cells[8].y,
        l.cells[0].y + CELL,
        "the ninth icon starts the second row"
    );
    assert_eq!(l.cells[8].x, l.cells[0].x);
}

#[test]
fn the_layout_stacks_header_separator_and_rows_without_gaps_and_scales() {
    for count in [1usize, 5, 6, 7, 18, 19, 64] {
        let one = Layout::new(96, count, 100);
        let two = Layout::new(192, count, 200);
        assert_eq!(
            (two.w, two.h),
            (2 * one.w, 2 * one.h),
            "{count} icons scale with the dpi"
        );
        assert_eq!(one.header.y + one.header.h, one.separator.y);
        assert_eq!(one.separator.y + one.separator.h, one.cells[0].y);
        let rows = count.div_ceil(one.cols) as i32;
        assert_eq!(one.h, one.cells[0].y + rows * CELL + 6);
        assert!(one.w >= MIN_W);
        for c in &one.cells {
            assert!(
                c.x >= 6 && c.x + c.w <= one.w - 6,
                "{count}: {c:?} inside the glass"
            );
        }
        // The grid is centred under the header.
        let first = one.cells[0].x - 6;
        let last = one.w - 6 - (one.cells[one.cols - 1].x + CELL);
        assert!((first - last).abs() <= 1, "{count}: {first} / {last}");
    }
}

#[test]
fn more_icons_than_the_cap_are_not_laid_out() {
    let l = Layout::new(96, MAX_SHOWN + 30, 100);
    assert_eq!(l.cells.len(), MAX_SHOWN);
}

#[test]
fn a_point_finds_its_icon_and_the_gaps_find_none() {
    let l = Layout::new(96, 5, 100);
    for (i, c) in l.cells.iter().enumerate() {
        let [x, y] = c.centre();
        assert_eq!(l.icon_at(x as i32, y as i32), Some(i));
        assert_eq!(
            l.icon_at(c.x, c.y),
            Some(i),
            "the top-left corner is inside"
        );
        assert_eq!(
            l.icon_at(c.x + c.w, c.y),
            if i + 1 < 5 { Some(i + 1) } else { None },
            "the far edge is the next cell's"
        );
    }
    assert_eq!(l.icon_at(0, 0), None);
    assert_eq!(
        l.icon_at(l.header.x + 2, l.header.y + 2),
        None,
        "the header is no icon"
    );
    let [px, py] = l.pin.centre();
    assert_eq!(
        l.icon_at(px as i32, py as i32),
        None,
        "the pin button is not an icon"
    );
}

#[test]
fn the_pin_button_ends_the_header_and_leaves_the_text_room() {
    for dpi in [96, 144, 192] {
        let l = Layout::new(dpi, 3, 140);
        assert_eq!(l.pin.x + l.pin.w, l.header.x + l.header.w, "flush right");
        assert_eq!(l.pin.w, px(super::super::super::PIN_BTN, dpi));
        assert!(l.pin.y >= l.header.y && l.pin.y + l.pin.h <= l.header.y + l.header.h);
        let text_x = l.header.x + px(style::ROW_PAD_X, dpi);
        assert!(
            text_x + 140 <= l.pin.x || l.w >= px(style::MAX_WIDTH, dpi) || dpi != 96,
            "the resting text fits before the pin"
        );
    }
    // A long resting text widens the popover, up to the menus' widest.
    assert!(Layout::new(96, 2, 300).w > MIN_W);
    assert_eq!(Layout::new(96, 2, 9000).w, style::MAX_WIDTH);
}
