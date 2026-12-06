use super::*;
use crate::popover::{pin_box, PIN_BTN};

fn r(x: i32, y: i32, w: i32, h: i32) -> IRect {
    IRect { x, y, w, h }
}

/// The table of docs/media-player.md 6.1, at 100 % scale, times `k`.
fn check_at(k: i32, dpi: u32) {
    let l = Layout::new(dpi, 0);
    let s = |v: i32| v * k;
    assert_eq!((l.w, l.h), (s(300), s(531)), "one player: 300 x 531");
    assert_eq!(l.cover, r(s(14), s(50), s(272), s(272)));
    assert_eq!(l.icon, r(s(14), s(20), s(16), s(16)));
    assert_eq!(l.title, r(s(14), s(334), s(272), s(20)));
    assert_eq!(l.artist, r(s(14), s(356), s(272), s(18)));
    assert_eq!(l.album, r(s(14), s(374), s(272), s(16)));
    assert_eq!(l.band, r(s(14), s(398), s(272), s(16)));
    assert_eq!(l.track, r(s(14), s(404), s(272), s(4)));
    assert_eq!(l.elapsed.y, s(414));
    assert_eq!(
        l.remaining.x + l.remaining.w,
        s(286),
        "right-aligned at 286"
    );
    assert_eq!(l.play, r(s(128), s(434), s(44), s(44)));
    assert_eq!(l.previous, r(s(72), s(438), s(36), s(36)));
    assert_eq!(l.next, r(s(192), s(438), s(36), s(36)));
    assert_eq!(l.shuffle, r(s(14), s(442), s(28), s(28)));
    assert_eq!(l.repeat, r(s(258), s(442), s(28), s(28)));
    assert_eq!(l.separators, [r(0, s(484), s(300), s(11))]);
    assert_eq!(l.open, r(s(6), s(495), s(288), s(28)));
    assert_eq!(l.pin, pin_box(r(s(14), s(14), s(272), s(28)), dpi));
    assert_eq!(l.pin.w, s(PIN_BTN));
    assert!(l.others_header.is_none() && l.rows.is_empty());
}

#[test]
fn the_boxes_of_the_table_at_100_percent() {
    check_at(1, 96);
}

#[test]
fn the_boxes_at_200_percent_are_exactly_double() {
    check_at(2, 192);
}

#[test]
fn other_players_add_a_header_rows_and_a_separator() {
    for (dpi, k) in [(96, 1), (192, 2)] {
        let heights: Vec<i32> = (0..=4).map(|n| Layout::new(dpi, n).h / k).collect();
        // 531; + 26 + 40 per other player + 11.
        assert_eq!(heights, [531, 608, 648, 688, 728], "dpi {dpi}");
    }
    let l = Layout::new(96, 2);
    assert_eq!(l.others_header, Some(r(14, 495, 272, 26)));
    assert_eq!(l.rows, [r(6, 521, 288, 40), r(6, 561, 288, 40)]);
    assert_eq!(l.row_art[0], r(14, 527, 28, 28));
    assert_eq!(l.row_play[1], r(258, 567, 28, 28));
    assert_eq!(l.separators, [r(0, 484, 300, 11), r(0, 601, 300, 11)]);
    assert_eq!(l.open, r(6, 612, 288, 28));
    assert_eq!(l.rows.len(), 2);
    assert_eq!(Layout::new(96, 9).rows.len(), 4, "at most four");
}

#[test]
fn every_box_lies_inside_the_glass_and_the_sections_do_not_overlap() {
    for dpi in [96, 120, 144, 192, 240] {
        let l = Layout::new(dpi, 4);
        let mut boxes = vec![
            l.icon, l.name, l.pin, l.cover, l.title, l.artist, l.album, l.band,
        ];
        boxes.extend([
            l.elapsed,
            l.remaining,
            l.shuffle,
            l.previous,
            l.play,
            l.next,
            l.repeat,
        ]);
        boxes.extend(l.rows.iter().chain(&l.row_art).chain(&l.row_play));
        boxes.extend(l.separators.iter().chain(l.others_header.iter()));
        boxes.push(l.open);
        for b in boxes {
            assert!(
                b.x >= 0 && b.y >= 0 && b.x + b.w <= l.w && b.y + b.h <= l.h,
                "{b:?} in {}x{} at {dpi}",
                l.w,
                l.h
            );
        }
        let stack = [
            l.cover, l.title, l.artist, l.album, l.band, l.elapsed, l.play,
        ];
        for pair in stack.windows(2) {
            assert!(pair[0].y + pair[0].h <= pair[1].y, "{pair:?} at {dpi}");
        }
        let pin_room = l.name.x + l.name.w;
        assert!(pin_room <= l.pin.x, "the name stops before the pin button");
    }
}

#[test]
fn the_height_does_not_depend_on_the_track() {
    let heights = |title: &str, artist: &str, album: &str| {
        let mut s = session(1, Status::Playing);
        (s.title, s.artist, s.album) = (title.into(), artist.into(), album.into());
        s.timeline = None;
        show(snap(s, vec![]));
        let m = popover(96);
        (m.layout.h, m.glass.height())
    };
    let full = heights("Title", "Artist", "Album");
    assert_eq!(heights("", "", ""), full, "empty fields keep their rows");
    assert_eq!(
        heights("A very long title ".repeat(20).as_str(), "x", "y"),
        full
    );
    assert_eq!(full.0, 531);
}

#[test]
fn the_popover_shrinks_to_fit_a_small_work_area() {
    show(snap(
        session(1, Status::Playing),
        vec![session(2, Status::Paused)],
    ));
    let anchor = Anchor::Below(Rect {
        left: 900,
        top: 5,
        right: 1000,
        bottom: 32,
    });
    // 608 px do not fit 500: the scale shrinks until it does.
    let small = Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 537,
    };
    let m = Media::with(anchor, small, 96, hooks());
    assert!(
        m.dpi < 96 && m.glass.height() <= 500,
        "{} px at {} dpi",
        m.glass.height(),
        m.dpi
    );
}

#[test]
fn a_new_player_makes_the_popover_taller_in_place() {
    let mut m = playing_alone();
    let before = m.glass;
    show(snap(
        session(1, Status::Playing),
        vec![session(2, Status::Paused)],
    ));
    let r = m.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!(m.glass.height() - before.height(), 608 - 531);
    assert_eq!(m.glass.top, before.top, "it stays under its anchor");
    show(snap(session(1, Status::Playing), vec![]));
    m.external_changed();
    assert_eq!(m.glass.height(), before.height());
}
