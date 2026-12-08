use super::*;

#[test]
fn the_empty_state_shows_the_grid_then_recent_rows() {
    let g = layout(&empty_view(8, 3), WORK, 96);
    let sections: Vec<Section> = g.headers().iter().map(|(s, _)| *s).collect();
    assert_eq!(sections, [Section::Pinned, Section::Recent]);
    let t0 = g.tile_rect(0).unwrap();
    assert_eq!((t0.width(), t0.height()), (100, 88));
    assert_eq!(g.tile_rect(5).unwrap().top, t0.top, "six per line");
    assert_eq!(g.tile_rect(6).unwrap().top, t0.top + 88);
    assert_eq!(g.tile_rect(5).unwrap().right - t0.left, 600);
    assert!(g.tile_rect(8).is_none());
    assert!(g.row_rect(0).unwrap().top >= g.tile_rect(7).unwrap().bottom);
    // 12 + 52 + (24 + 2 × 88 + 24 + 3 × 40) + 48 + 12
    assert_eq!(g.glass().height(), 12 + 52 + 24 + 176 + 24 + 120 + 48 + 12);
}

#[test]
fn the_grid_holds_at_most_18_tiles() {
    let g = layout(&empty_view(30, 0), WORK, 96);
    assert!(g.tile_rect(17).is_some());
    assert!(g.tile_rect(18).is_none());
}

#[test]
fn a_query_hides_the_grid() {
    let v = View {
        tiles: (0..8).map(tile).collect(),
        ..query_view(2)
    };
    let g = layout(&v, WORK, 96);
    assert!(g.tile_rect(0).is_none());
    assert!(g.headers().iter().all(|(s, _)| *s != Section::Pinned));
}

#[test]
fn no_pins_puts_the_hint_in_the_grids_place() {
    let v = View {
        hint: Some(Hint::NoPins),
        rows: vec![row(Section::Recent)],
        ..View::default()
    };
    let g = layout(&v, WORK, 96);
    let hint = g.hint_rect().unwrap();
    assert!(hint.bottom <= g.row_rect(0).unwrap().top);
    assert_eq!(g.headers()[0].0, Section::Pinned);
    assert_eq!(hint.height(), 40);
}

#[test]
fn loading_and_no_results_hints_follow_the_rows() {
    let v = View {
        hint: Some(Hint::LoadingApps),
        ..query_view(1)
    };
    let g = layout(&v, WORK, 96);
    assert_eq!(g.hint_rect().unwrap().top, g.row_rect(1).unwrap().bottom);
    let v = View {
        query: "zz".into(),
        hint: Some(Hint::NoResults),
        ..View::default()
    };
    let g = layout(&v, WORK, 96);
    assert_eq!(g.hint_rect().unwrap().top, g.field().bottom);
    assert_eq!(g.glass().height(), 12 + 52 + 40 + 48 + 12);
}

#[test]
fn an_open_menu_replaces_the_list() {
    let g = layout(&menu_view(3), WORK, 96);
    assert_eq!(g.rows_visible(), 0);
    assert!(g.headers().is_empty());
    assert_eq!(g.menu_rects().len(), 3);
    assert_eq!(g.menu_rects()[0].top, g.field().bottom);
    assert_eq!(g.glass().height(), 12 + 52 + 120 + 48 + 12);
    let r = g.menu_rects()[1];
    assert_eq!(g.menu_hit(r.left + 3, r.top + 3), Some(1));
    assert_eq!(g.hit(r.left + 3, r.top + 3), None);
    assert_eq!(g.menu_hit(r.left, g.glass().top), None);
}

#[test]
fn hit_test_finds_rows_tiles_footer_items_and_the_field() {
    let g = layout(&empty_view(8, 2), WORK, 96);
    let mid = |r: RectI| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    for i in 0..8 {
        let (x, y) = mid(g.tile_rect(i).unwrap());
        assert_eq!(g.hit(x, y), Some(Focus::Tile(i)));
    }
    for i in 0..2 {
        let (x, y) = mid(g.row_rect(i).unwrap());
        assert_eq!(g.hit(x, y), Some(Focus::Row(i)));
    }
    for item in [
        FooterItem::Account,
        FooterItem::WindowsStart,
        FooterItem::Power,
    ] {
        let (x, y) = mid(g.footer_rect(item));
        assert_eq!(g.hit(x, y), Some(Focus::Footer(item)));
    }
    let (x, y) = mid(g.field());
    assert_eq!(g.hit(x, y), Some(Focus::Field));
}

#[test]
fn hit_test_edges_are_half_open_and_gaps_are_empty() {
    let g = layout(&query_view(3), WORK, 96);
    let r = g.row_rect(1).unwrap();
    assert_eq!(g.hit(r.left, r.top), Some(Focus::Row(1)));
    assert_eq!(g.hit(r.right - 1, r.bottom - 1), Some(Focus::Row(1)));
    assert_eq!(g.hit(r.right, r.top), None, "the padding right of a row");
    let (_, header) = g.headers()[0];
    assert_eq!(
        g.hit(header.left + 5, header.top + 5),
        None,
        "a header is not an item"
    );
    assert_eq!(
        g.hit(g.glass().left - 1, g.glass().top + 60),
        None,
        "the film"
    );
    assert_eq!(
        g.hit(g.glass().left + 2, g.glass().top + 2),
        None,
        "the glass padding"
    );
    let below = g.glass().bottom + 5;
    assert_eq!(g.hit(g.glass().left + 100, below), None);
}

#[test]
fn hit_test_ignores_scrolled_out_rows_and_follows_scrolling() {
    let v = View {
        first_row: 20,
        ..query_view(40)
    };
    let g = layout(&v, WORK, 96);
    let r = g.row_rect(20).unwrap();
    assert_eq!(g.hit(r.left + 4, r.top + 4), Some(Focus::Row(20)));
    assert!(g.row_rect(0).is_none());
}

#[test]
fn footer_items_do_not_overlap_and_sit_at_the_bottom_right() {
    for dpi in [96, 144, 192] {
        let g = layout(&query_view(3), work_for(dpi), dpi);
        let (a, w, p) = (
            g.footer_rect(FooterItem::Account),
            g.footer_rect(FooterItem::WindowsStart),
            g.footer_rect(FooterItem::Power),
        );
        assert!(a.right <= w.left && w.right <= p.left, "dpi {dpi}");
        assert_eq!(p.right, g.glass().right - s(PAD, dpi));
        assert!(p.bottom <= g.glass().bottom - s(PAD, dpi));
        assert_eq!(a.height(), s(FOOTER_H, dpi));
    }
}

#[test]
fn caret_rect_follows_the_text_width() {
    let g = layout(&query_view(1), WORK, 96);
    let c = g.caret_rect(0);
    assert_eq!(c.left, g.field().left + 42);
    assert_eq!((c.width(), c.height()), (2, 24));
    assert_eq!(c.top, g.field().top + (52 - 24) / 2);
    assert_eq!(g.caret_rect(100).left, c.left + 100);
    assert_eq!(g.caret_rect(-5).left, c.left, "never left of the text");
    let g = layout(&query_view(1), work_for(192), 192);
    assert_eq!(g.caret_rect(0).width(), 4);
}

#[test]
fn the_caret_stays_inside_the_field_for_a_long_query() {
    for dpi in [96, 192] {
        let g = layout(&query_view(1), work_for(dpi), dpi);
        let far = g.caret_rect(100_000);
        assert_eq!(far.right, g.field().right, "dpi {dpi}");
        assert_eq!(far.width(), s(CARET_W, dpi));
        assert_eq!(g.caret_rect(i32::MAX / 2).left, far.left);
        let edge = g.field().right - s(TEXT_INSET, dpi) - g.field().left;
        assert!(
            g.caret_rect(edge - 100).right < g.field().right,
            "a caret that fits is not moved"
        );
    }
}

#[test]
fn max_first_row_is_where_the_last_row_meets_the_bottom() {
    let v = query_view(40);
    // 41 rows (top hit and 40). List area 476: the last 11 rows are 440, a 12th would make 480.
    assert_eq!(max_first_row(&v, WORK, 96), 30);
    let g = layout(
        &View {
            first_row: 30,
            ..v.clone()
        },
        WORK,
        96,
    );
    assert!(g
        .row_rect(40)
        .is_some_and(|r| r.bottom <= g.footer_rect(FooterItem::Account).top));
    assert_eq!(
        max_first_row(&query_view(3), WORK, 96),
        0,
        "a list that fits never scrolls"
    );
    assert_eq!(max_first_row(&View::default(), WORK, 96), 0);
    assert_eq!(max_first_row(&menu_view(7), WORK, 96), 0);
}

#[test]
fn a_first_row_past_the_end_is_clamped_to_the_last_full_page() {
    let v = query_view(40);
    let max = max_first_row(&v, WORK, 96);
    let g = layout(
        &View {
            first_row: 1_000,
            ..v.clone()
        },
        WORK,
        96,
    );
    assert_eq!(
        g,
        layout(
            &View {
                first_row: max,
                ..v.clone()
            },
            WORK,
            96
        )
    );
    assert!(g.row_rect(40).is_some(), "the last row is on screen");
    assert!(g.rows_visible() >= 11, "no blank space below the last row");
    // A list that shrank under a scrolled view (the query got narrower).
    let shrunk = View {
        first_row: 30,
        ..query_view(5)
    };
    let g = layout(&shrunk, WORK, 96);
    assert!(g.row_rect(0).is_some(), "everything fits again");
    assert_eq!(g.rows_visible(), 6);
    // The trailing hint counts: it must fit too.
    let v = View {
        hint: Some(Hint::LoadingApps),
        first_row: 99,
        ..query_view(40)
    };
    let g = layout(&v, WORK, 96);
    assert!(g.hint_rect().is_some() && g.row_rect(40).is_some());
}

#[test]
fn scroll_to_never_goes_past_the_last_full_page() {
    let v = View {
        first_row: 1_000,
        ..query_view(40)
    };
    assert_eq!(scroll_to(&v, WORK, 96, 40), 30);
    assert_eq!(
        scroll_to(&v, WORK, 96, 100),
        30,
        "no such row: the clamped scroll"
    );
    let v = View {
        first_row: 5,
        ..query_view(3)
    };
    assert_eq!(scroll_to(&v, WORK, 96, 2), 0);
}

#[test]
fn scroll_to_moves_the_least_that_shows_the_row() {
    let v = query_view(40);
    assert_eq!(scroll_to(&v, WORK, 96, 3), 0, "already visible");
    let first = scroll_to(&v, WORK, 96, 30);
    assert!(first > 0 && first <= 30);
    let g = layout(
        &View {
            first_row: first,
            ..v.clone()
        },
        WORK,
        96,
    );
    assert!(g.row_rect(30).is_some());
    let one_less = layout(
        &View {
            first_row: first - 1,
            ..v.clone()
        },
        WORK,
        96,
    );
    assert!(one_less.row_rect(30).is_none(), "the smallest scroll");
    let scrolled = View {
        first_row: 25,
        ..v.clone()
    };
    assert_eq!(scroll_to(&scrolled, WORK, 96, 10), 10, "scrolls back up");
    assert_eq!(scroll_to(&scrolled, WORK, 96, 26), 25, "visible: unchanged");
    assert_eq!(scroll_to(&View::default(), WORK, 96, 4), 0);
}
