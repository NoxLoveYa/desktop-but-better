use super::*;
use crate::popover::IRect;
use crate::window_cards::layout::{layout, Limits, Mode};

fn grid(count: usize, limits: Limits) -> CardsLayout {
    layout(count, Mode::Grid, limits, 96)
}

/// 60 cards, 9 columns, 4 visible rows of 7.
fn scrolling() -> CardsLayout {
    grid(
        60,
        Limits {
            max_w: 1766,
            max_h: 864,
        },
    )
}

#[test]
fn left_right_tab_wrap_through_all_the_cards() {
    assert_eq!(step(0, 5, 3, Move::Right), 1);
    assert_eq!(step(4, 5, 3, Move::Right), 0);
    assert_eq!(step(4, 5, 3, Move::Next), 0);
    assert_eq!(step(0, 5, 3, Move::Left), 4);
    assert_eq!(step(0, 5, 3, Move::Prev), 4);
    assert_eq!(step(3, 5, 3, Move::Left), 2);
    assert_eq!(step(0, 1, 1, Move::Right), 0);
}

#[test]
fn home_and_end_jump_to_the_ends() {
    assert_eq!(step(3, 7, 3, Move::Home), 0);
    assert_eq!(step(3, 7, 3, Move::End), 6);
}

#[test]
fn up_and_down_keep_the_column() {
    // 3 columns: rows 0 1 2 / 3 4 5 / 6 7 8.
    assert_eq!(step(1, 9, 3, Move::Down), 4);
    assert_eq!(step(4, 9, 3, Move::Up), 1);
    // Wrapping between the first and the last row.
    assert_eq!(step(7, 9, 3, Move::Down), 1);
    assert_eq!(step(1, 9, 3, Move::Up), 7);
}

#[test]
fn up_and_down_meet_a_short_last_row() {
    // 3 columns, 8 cards: the last row is 6 7.
    assert_eq!(step(2, 8, 3, Move::Up), 5);
    assert_eq!(step(5, 8, 3, Move::Down), 7);
    assert_eq!(step(7, 8, 3, Move::Down), 1);
    assert_eq!(step(0, 8, 3, Move::Up), 6);
}

#[test]
fn a_list_goes_up_and_down_by_one_and_wraps() {
    assert_eq!(step(0, 4, 1, Move::Down), 1);
    assert_eq!(step(3, 4, 1, Move::Down), 0);
    assert_eq!(step(0, 4, 1, Move::Up), 3);
    assert_eq!(step(2, 4, 1, Move::Up), 1);
}

#[test]
fn a_row_of_cards_ignores_up_and_down() {
    assert_eq!(step(2, 5, 5, Move::Up), 2);
    assert_eq!(step(2, 5, 5, Move::Down), 2);
}

#[test]
fn nothing_to_select_gives_zero_and_a_stale_selection_is_clamped() {
    assert_eq!(step(3, 0, 3, Move::Right), 0);
    assert_eq!(step(9, 4, 2, Move::Home), 0);
    assert_eq!(step(9, 4, 2, Move::Right), 0);
}

#[test]
fn keys_map_to_moves() {
    assert_eq!(Move::from_vk(0x25), Some(Move::Left));
    assert_eq!(Move::from_vk(0x27), Some(Move::Right));
    assert_eq!(Move::from_vk(0x26), Some(Move::Up));
    assert_eq!(Move::from_vk(0x28), Some(Move::Down));
    assert_eq!(Move::from_vk(0x24), Some(Move::Home));
    assert_eq!(Move::from_vk(0x23), Some(Move::End));
    assert_eq!(Move::from_vk(0x09), Some(Move::Next));
    assert_eq!(Move::from_vk(0x41), None);
}

#[test]
fn scrolling_into_view_moves_the_fewest_rows() {
    assert_eq!(scroll_into_view(2, 3, 4), 2);
    assert_eq!(scroll_into_view(2, 5, 4), 2);
    assert_eq!(scroll_into_view(2, 6, 4), 3);
    assert_eq!(scroll_into_view(2, 0, 4), 0);
    assert_eq!(scroll_into_view(2, 1, 4), 1);
}

#[test]
fn the_wheel_stays_within_the_rows() {
    assert_eq!(scrolled(0, -3, 7, 4), 0);
    assert_eq!(scrolled(1, 1, 7, 4), 2);
    assert_eq!(scrolled(2, 5, 7, 4), 3);
    assert_eq!(scrolled(0, 1, 3, 4), 0);
}

#[test]
fn a_hit_names_the_card_and_its_close_glyph() {
    let l = layout(
        3,
        Mode::Row,
        Limits {
            max_w: 1888,
            max_h: 1000,
        },
        96,
    );
    let c = l.cards[1];
    let mid = |r: IRect| (r.x + r.w / 2, r.y + r.h / 2);
    let (x, y) = mid(c.thumb_box);
    assert_eq!(
        l.hit(x, y),
        Some(Hit {
            index: 1,
            close: false
        })
    );
    let (x, y) = mid(c.close);
    assert_eq!(
        l.hit(x, y),
        Some(Hit {
            index: 1,
            close: true
        })
    );
    // The card's corner, its first and last pixel, and the gap between two cards.
    assert_eq!(l.hit(c.card.x, c.card.y).map(|h| h.index), Some(1));
    assert_eq!(
        l.hit(c.card.x + c.card.w - 1, c.card.y + c.card.h - 1)
            .map(|h| h.index),
        Some(1)
    );
    assert_eq!(l.hit(c.card.x + c.card.w, c.card.y), None);
    assert_eq!(l.hit(c.card.x - 1, c.card.y), None);
    // The panel's padding and outside it.
    assert_eq!(l.hit(2, 2), None);
    assert_eq!(l.hit(-5, 40), None);
    assert_eq!(l.hit(40, l.panel.h + 5), None);
}

#[test]
fn a_hit_in_a_scrolled_view_is_the_absolute_index() {
    let mut l = scrolling();
    l.set_first_row(2);
    let c = l.cards[10];
    assert_eq!(
        l.hit(c.card.x + 3, c.card.y + 3).map(|h| h.index),
        Some(2 * 9 + 10)
    );
    // The first visible card is card 18.
    let c = l.cards[0];
    assert_eq!(l.hit(c.card.x + 3, c.card.y + 3).map(|h| h.index), Some(18));
}

#[test]
fn a_hit_in_list_mode_is_a_row() {
    let l = layout(
        5,
        Mode::Row,
        Limits {
            max_w: 100,
            max_h: 1000,
        },
        96,
    );
    assert!(l.list_mode);
    let r = l.cards[3];
    assert_eq!(
        l.hit(r.card.x + 5, r.card.y + 5),
        Some(Hit {
            index: 3,
            close: false
        })
    );
    let c = r.close;
    assert_eq!(
        l.hit(c.x + 1, c.y + 1),
        Some(Hit {
            index: 3,
            close: true
        })
    );
}

#[test]
fn moving_the_selection_scrolls_it_into_view() {
    let mut l = scrolling();
    // Down from card 3 goes by columns: rows 0 to 3 are visible, row 4 is not.
    let mut sel = 3;
    for _ in 0..4 {
        sel = l.move_selection(sel, Move::Down);
    }
    assert_eq!(sel, 3 + 4 * 9);
    assert_eq!(l.first_row, 1);
    assert!(l.rects(sel).is_some());
    // End goes to the last card and scrolls to the end; Home comes back.
    sel = l.move_selection(sel, Move::End);
    assert_eq!((sel, l.first_row), (59, 3));
    assert!(l.rects(59).is_some());
    sel = l.move_selection(sel, Move::Home);
    assert_eq!((sel, l.first_row), (0, 0));
    // Up from the first row wraps to the last, scrolling there.
    sel = l.move_selection(sel, Move::Up);
    assert_eq!(sel, 54);
    assert_eq!(l.first_row, 3);
}

#[test]
fn showing_a_card_in_view_does_not_scroll() {
    let mut l = scrolling();
    assert!(!l.show(20));
    assert!(l.show(40));
    assert_eq!(l.first_row, 1);
}
