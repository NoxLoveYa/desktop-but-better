use super::*;
use crate::window_cards::layout::{layout, Limits, Mode};

fn sources(n: usize) -> Vec<ThumbSource> {
    (0..n)
        .map(|i| ThumbSource {
            hwnd: 1000 + i as isize,
            minimized: false,
        })
        .collect()
}

fn scrolling() -> CardsLayout {
    layout(
        60,
        Mode::Grid,
        Limits {
            max_w: 1766,
            max_h: 864,
        },
        96,
    )
}

#[test]
fn every_visible_card_wants_a_thumbnail() {
    let l = layout(
        4,
        Mode::Row,
        Limits {
            max_w: 1888,
            max_h: 1000,
        },
        96,
    );
    assert_eq!(
        wanted(&l, &sources(4)),
        vec![(0, 1000), (1, 1001), (2, 1002), (3, 1003)]
    );
}

#[test]
fn list_mode_wants_none() {
    let l = layout(
        30,
        Mode::Row,
        Limits {
            max_w: 300,
            max_h: 1000,
        },
        96,
    );
    assert!(l.list_mode);
    assert!(wanted(&l, &sources(30)).is_empty());
}

#[test]
fn only_the_visible_rows_want_one_and_never_more_than_forty() {
    let mut l = scrolling();
    let first = wanted(&l, &sources(60));
    assert_eq!(first.len(), 36);
    assert_eq!(first[0], (0, 1000));
    l.set_first_row(3);
    let last = wanted(&l, &sources(60));
    assert_eq!(last.len(), 33);
    assert_eq!(last[0], (27, 1027));
    assert_eq!(last[32], (59, 1059));
    assert!(first.len() <= MAX_VISIBLE && last.len() <= MAX_VISIBLE);
}

#[test]
fn a_card_without_a_window_is_skipped() {
    let l = layout(
        4,
        Mode::Row,
        Limits {
            max_w: 1888,
            max_h: 1000,
        },
        96,
    );
    assert_eq!(wanted(&l, &sources(2)), vec![(0, 1000), (1, 1001)]);
}

#[test]
fn scrolling_releases_the_cards_that_left_and_registers_the_ones_that_came() {
    let mut l = scrolling();
    let src = sources(60);
    let have: Vec<isize> = wanted(&l, &src).iter().map(|&(_, h)| h).collect();
    l.set_first_row(1);
    let want = wanted(&l, &src);
    // Row 0 (cards 0 to 8) left, row 4 (cards 36 to 44) came; the rest stays registered.
    assert_eq!(released(&have, &want), (1000..1009).collect::<Vec<_>>());
    assert_eq!(
        added(&have, &want)
            .iter()
            .map(|&(i, _)| i)
            .collect::<Vec<_>>(),
        (36..45).collect::<Vec<_>>()
    );
}

#[test]
fn nothing_changes_when_the_view_does_not() {
    let l = scrolling();
    let src = sources(60);
    let want = wanted(&l, &src);
    let have: Vec<isize> = want.iter().map(|&(_, h)| h).collect();
    assert!(released(&have, &want).is_empty());
    assert!(added(&have, &want).is_empty());
}

#[test]
fn a_list_that_lost_a_window_releases_only_its_thumbnail() {
    let l = layout(
        3,
        Mode::Row,
        Limits {
            max_w: 1888,
            max_h: 1000,
        },
        96,
    );
    let mut src = sources(4);
    let have: Vec<isize> = wanted(&layout_for(4), &src)
        .iter()
        .map(|&(_, h)| h)
        .collect();
    src.remove(1);
    let want = wanted(&l, &src);
    assert_eq!(released(&have, &want), vec![1001]);
    // The cards after it moved up a place: the same windows, new indices.
    assert!(added(&have, &want).is_empty());
    assert_eq!(want, vec![(0, 1000), (1, 1002), (2, 1003)]);
}

fn placed(x: i32, minimized: bool) -> Placed {
    Placed {
        thumb_box: IRect {
            x,
            y: 10,
            w: 200,
            h: 120,
        },
        source: (1920, 1080),
        minimized,
    }
}

#[test]
fn a_resized_window_is_placed_again_without_a_new_probe() {
    let resized = Placed {
        source: (800, 600),
        ..placed(5, false)
    };
    assert_eq!(work(Some(placed(5, false)), resized), Work::Place);
    assert_eq!(work(Some(resized), resized), Work::Nothing);
}

#[test]
fn a_paint_that_changes_nothing_asks_dwm_nothing() {
    assert_eq!(
        work(Some(placed(5, false)), placed(5, false)),
        Work::Nothing
    );
}

#[test]
fn a_moved_box_places_again_and_a_changed_minimised_state_probes_again() {
    assert_eq!(work(Some(placed(5, false)), placed(9, false)), Work::Place);
    assert_eq!(
        work(Some(placed(5, false)), placed(5, true)),
        Work::ProbeAndPlace
    );
    assert_eq!(work(None, placed(5, false)), Work::ProbeAndPlace);
}

fn layout_for(n: usize) -> CardsLayout {
    layout(
        n,
        Mode::Row,
        Limits {
            max_w: 1888,
            max_h: 1000,
        },
        96,
    )
}

#[test]
fn a_set_that_was_never_synced_has_no_thumbnails_and_shows_icons() {
    let t = Thumbs::new();
    assert_eq!(t.live(), 0);
    assert!(t.placeholder(0));
    // Releasing nothing is fine, and so is raising with no layer.
    let mut t = t;
    t.raise();
    t.release();
}
