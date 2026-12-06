use super::*;
use crate::popover::{pin_box, PIN_BTN};
use dbb_win::media::Cover;

fn r(x: i32, y: i32, w: i32, h: i32) -> IRect {
    IRect { x, y, w, h }
}

/// Everything there: a timeline, three text rows, the volume row, a square cover, no other players.
fn full() -> Shape {
    Shape::default()
}

fn rows(n: usize) -> Shape {
    Shape { rows: n, ..full() }
}

/// The table of docs/media-player.md 6.1, at 100 % scale, times `k`.
fn check_at(k: i32, dpi: u32) {
    let l = Layout::new(dpi, full());
    let s = |v: i32| v * k;
    assert_eq!((l.w, l.h), (s(300), s(555)), "one player: 300 x 555");
    assert_eq!(l.cover, r(s(14), s(50), s(272), s(272)));
    assert_eq!(l.icon, r(s(14), s(20), s(16), s(16)));
    assert_eq!(l.title, r(s(14), s(332), s(272), s(20)));
    assert_eq!(l.artist, r(s(14), s(354), s(272), s(18)));
    assert_eq!(l.album, r(s(14), s(372), s(272), s(16)));
    assert_eq!(l.band, r(s(14), s(392), s(272), s(16)));
    assert_eq!(l.track, r(s(14), s(398), s(272), s(4)));
    assert_eq!(l.elapsed.y, s(408));
    assert_eq!(
        l.remaining.x + l.remaining.w,
        s(286),
        "right-aligned at 286"
    );
    assert_eq!(l.play, r(s(130), s(428), s(40), s(40)));
    assert_eq!(l.previous, r(s(74), s(432), s(32), s(32)));
    assert_eq!(l.next, r(s(194), s(432), s(32), s(32)));
    assert_eq!(l.shuffle, r(s(14), s(434), s(28), s(28)));
    assert_eq!(l.repeat, r(s(258), s(434), s(28), s(28)));
    assert_eq!(l.mute, r(s(14), s(474), s(28), s(28)));
    assert_eq!(l.slider, r(s(48), s(472), s(162), s(32)));
    assert_eq!(l.vtrack, r(s(56), s(486), s(146), s(4)));
    assert_eq!(l.level, r(s(214), s(472), s(72), s(32)));
    assert_eq!(l.separators, [r(0, s(508), s(300), s(11))]);
    assert_eq!(l.open, r(s(6), s(519), s(288), s(28)));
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
fn the_height_of_every_case_with_and_without_the_timeline_and_the_volume_row() {
    let h = |shape: Shape| Layout::new(96, shape).h;
    assert_eq!(h(full()), 555, "timeline, volume");
    assert_eq!(
        h(Shape {
            seek: false,
            ..full()
        }),
        523,
        "no timeline: the band and the times collapse (32)"
    );
    assert_eq!(
        h(Shape {
            volume: false,
            ..full()
        }),
        519,
        "no volume row (36)"
    );
    assert_eq!(
        h(Shape {
            seek: false,
            volume: false,
            ..full()
        }),
        487,
        "neither"
    );
    // The same at 200 %.
    assert_eq!(Layout::new(192, full()).h, 2 * 555);
    assert_eq!(
        Layout::new(
            192,
            Shape {
                seek: false,
                ..full()
            }
        )
        .h,
        2 * 523
    );
}

#[test]
fn shuffle_and_repeat_being_absent_changes_neither_the_height_nor_the_play_button() {
    // They are drawn or not; the row and the play button stay (the shape has no field for them).
    let mut s = session(1, Status::Playing);
    let with = {
        show(snap(s.clone(), vec![]));
        popover(96)
    };
    s.controls = Controls::PLAY
        | Controls::PAUSE
        | Controls::TOGGLE
        | Controls::PREVIOUS
        | Controls::NEXT
        | Controls::SEEK;
    s.shuffle = None;
    s.repeat = None;
    show(snap(s, vec![]));
    let without = popover(96);
    assert_eq!(with.layout.h, without.layout.h);
    assert_eq!(with.layout.play, without.layout.play);
    let play = with.layout.play;
    assert_eq!(play.x + play.w / 2, 150, "the play button stays centred");
    assert!(!without.present(Target::Shuffle) && !without.present(Target::Repeat));
}

#[test]
fn an_empty_text_row_leaves_no_gap() {
    let h = |shape: Shape| Layout::new(96, shape).h;
    assert_eq!(
        h(Shape {
            artist: false,
            ..full()
        }),
        555 - 18
    );
    assert_eq!(
        h(Shape {
            album: false,
            ..full()
        }),
        555 - 16
    );
    assert_eq!(
        h(Shape {
            artist: false,
            album: false,
            ..full()
        }),
        555 - 34
    );
    let l = Layout::new(
        96,
        Shape {
            artist: false,
            album: false,
            ..full()
        },
    );
    assert_eq!(l.artist.h + l.album.h, 0, "the rows are not there");
    assert_eq!(
        l.band.y - (l.title.y + 22),
        4,
        "the seek band follows the title at the usual gap"
    );
}

#[test]
fn no_gap_between_two_groups_is_wider_than_twelve_pixels() {
    for (artist, album, seek, volume) in [
        (true, true, true, true),
        (true, true, false, true),
        (true, true, true, false),
        (false, false, false, false),
        (true, false, true, true),
    ] {
        let shape = Shape {
            artist,
            album,
            seek,
            volume,
            ..full()
        };
        let l = Layout::new(96, shape);
        let stack: Vec<IRect> = [
            l.cover, l.title, l.artist, l.album, l.band, l.elapsed, l.play, l.slider,
        ]
        .into_iter()
        .filter(|b| b.h > 0)
        .collect();
        for pair in stack.windows(2) {
            let gap = pair[1].y - (pair[0].y + pair[0].h);
            assert!(
                (0..=12).contains(&gap),
                "{shape:?}: {gap} px between {:?} and {:?}",
                pair[0],
                pair[1]
            );
        }
        let last = l.separators[0].y - (stack[stack.len() - 1].y + stack[stack.len() - 1].h);
        assert!(last <= 12, "{shape:?}: {last} px above the separator");
    }
}

fn cover_of(w: u32, h: u32) -> Option<std::sync::Arc<Cover>> {
    Some(std::sync::Arc::new(Cover {
        hash: 1,
        source: (w, h),
        small: None,
        big: None,
    }))
}

fn cover_height_of(source: Option<(u32, u32)>) -> i32 {
    let mut s = session(1, Status::Playing);
    s.cover = source.and_then(|(w, h)| cover_of(w, h));
    Shape::of(Some(&snap(s, vec![]))).cover_h
}

#[test]
fn the_cover_box_takes_the_aspect_of_the_picture_between_16_9_wide_and_9_16_tall() {
    assert_eq!(cover_height_of(Some((1920, 1080))), 153, "16:9");
    assert_eq!(cover_height_of(Some((640, 360))), 153);
    assert_eq!(cover_height_of(Some((500, 500))), 272, "1:1");
    assert_eq!(cover_height_of(Some((1080, 1920))), 484, "9:16");
    assert_eq!(
        cover_height_of(Some((4000, 100))),
        153,
        "a banner is held at 16:9"
    );
    assert_eq!(
        cover_height_of(Some((100, 4000))),
        484,
        "a strip is held at 9:16"
    );
    assert_eq!(cover_height_of(None), 272, "no cover: the square plate");
    assert_eq!(
        cover_height_of(Some((0, 0))),
        272,
        "an unknown shape: square"
    );
    // The box is always the full content width.
    for h in [153, 272, 484] {
        let l = Layout::new(
            96,
            Shape {
                cover_h: h,
                ..full()
            },
        );
        assert_eq!((l.cover.w, l.cover.h), (272, h));
    }
}

#[test]
fn the_popover_height_follows_the_cover_and_the_box_is_not_letterboxed() {
    let l = |h| {
        Layout::new(
            96,
            Shape {
                cover_h: h,
                ..full()
            },
        )
    };
    assert_eq!(
        l(153).h,
        555 - 119,
        "a 16:9 cover is 119 px shorter than a square"
    );
    assert_eq!(l(484).h, 555 + 212);
    for dpi in [96, 192] {
        let wide = Layout::new(
            dpi,
            Shape {
                cover_h: 153,
                ..full()
            },
        );
        let side = crate::menu::style::px(272, dpi) as u32;
        // The image the worker makes for this width is as tall as the box (within a pixel).
        let image_h = dbb_win::media::cover_height(side, 1920, 1080) as i32;
        assert!(
            (wide.cover.h - image_h).abs() <= 1,
            "{} vs {image_h} at {dpi}",
            wide.cover.h
        );
    }
}

#[test]
fn other_players_add_a_header_rows_and_a_separator() {
    for (dpi, k) in [(96, 1), (192, 2)] {
        let heights: Vec<i32> = (0..=4).map(|n| Layout::new(dpi, rows(n)).h / k).collect();
        // 555; + 26 + 40 per other player + 11.
        assert_eq!(heights, [555, 632, 672, 712, 752], "dpi {dpi}");
    }
    let l = Layout::new(96, rows(2));
    assert_eq!(l.others_header, Some(r(14, 519, 272, 26)));
    assert_eq!(l.rows, [r(6, 545, 288, 40), r(6, 585, 288, 40)]);
    assert_eq!(l.row_art[0], r(14, 551, 28, 28));
    assert_eq!(l.row_play[1], r(258, 591, 28, 28));
    assert_eq!(l.separators, [r(0, 508, 300, 11), r(0, 625, 300, 11)]);
    assert_eq!(l.open, r(6, 636, 288, 28));
    assert_eq!(l.rows.len(), 2);
    assert_eq!(Layout::new(96, rows(9)).rows.len(), 4, "at most four");
}

#[test]
fn every_box_lies_inside_the_glass_and_the_sections_do_not_overlap() {
    for dpi in [96, 120, 144, 192, 240] {
        let l = Layout::new(dpi, rows(4));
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
            l.mute,
            l.slider,
            l.vtrack,
            l.level,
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
            l.cover, l.title, l.artist, l.album, l.band, l.elapsed, l.play, l.slider,
        ];
        for pair in stack.windows(2) {
            // Each box is rounded on its own at a scale like 125 %: a pixel of overlap is the rounding.
            assert!(pair[0].y + pair[0].h <= pair[1].y + 1, "{pair:?} at {dpi}");
        }
        let row = [l.mute, l.slider, l.level];
        for pair in row.windows(2) {
            assert!(
                pair[0].x + pair[0].w <= pair[1].x,
                "{pair:?}: the row runs left to right"
            );
        }
        let pin_room = l.name.x + l.name.w;
        assert!(pin_room <= l.pin.x, "the name stops before the pin button");
    }
}

#[test]
fn the_height_follows_the_track_only_through_what_is_there() {
    let heights = |title: &str, artist: &str, album: &str| {
        let mut s = session(1, Status::Playing);
        (s.title, s.artist, s.album) = (title.into(), artist.into(), album.into());
        s.timeline = None;
        show(snap(s, vec![]));
        let m = popover(96);
        (m.layout.h, m.glass.height())
    };
    let full_text = heights("Title", "Artist", "Album");
    assert_eq!(
        heights("A very long title ".repeat(20).as_str(), "x", "y"),
        full_text
    );
    assert_eq!(
        heights("", "Artist", "Album"),
        full_text,
        "an empty title shows the app name"
    );
    assert_eq!(heights("Title", "", "Album").0, full_text.0 - 18);
    assert_eq!(heights("Title", "", "").0, full_text.0 - 34);
    assert_eq!(
        full_text.0, 487,
        "no timeline, no volume level read: neither band is there"
    );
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
    // 632 px do not fit 500: the scale shrinks until it does.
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
    assert_eq!(m.glass.height() - before.height(), 632 - 555);
    assert_eq!(m.glass.top, before.top, "it stays under its anchor");
    show(snap(session(1, Status::Playing), vec![]));
    m.external_changed();
    assert_eq!(m.glass.height(), before.height());
}

#[test]
fn a_cover_of_another_shape_refits_the_popover_in_place() {
    let mut m = playing_alone();
    let before = m.glass;
    let mut s = session(1, Status::Playing);
    s.cover = cover_of(1920, 1080);
    show(snap(s, vec![]));
    let reply = m.external_changed();
    assert!(reply.redraw && !reply.close);
    assert_eq!(m.layout.cover.h, 153);
    assert_eq!(before.height() - m.glass.height(), 119);
    assert_eq!(m.glass.top, before.top, "it stays under its anchor");
    // A 9:16 track after it: taller than the square.
    let mut s = session(1, Status::Playing);
    s.cover = cover_of(1080, 1920);
    show(snap(s, vec![]));
    m.external_changed();
    assert_eq!(m.layout.cover.h, 484);
    // No cover again: the square.
    show(snap(session(1, Status::Playing), vec![]));
    m.external_changed();
    assert_eq!(m.glass.height(), before.height());
}

#[test]
fn a_timeline_that_arrives_adds_the_band_and_one_that_goes_takes_it_away() {
    let mut s = session(1, Status::Playing);
    let timeline = s.timeline.take();
    show(snap(s.clone(), vec![]));
    let mut m = popover(96);
    let bare = m.glass.height();
    assert_eq!(m.layout.band.h, 0, "no band, no times");
    assert_eq!(
        m.layout.track.h + m.layout.elapsed.h + m.layout.remaining.h,
        0
    );
    assert_eq!(
        m.layout.target_at(150, 395),
        None,
        "nothing to point at where the band would be"
    );
    assert!(!m.present(Target::Seek));
    s.timeline = timeline;
    show(snap(s.clone(), vec![]));
    assert!(m.external_changed().redraw);
    assert_eq!(m.glass.height() - bare, 32);
    assert_eq!(m.layout.band, r(14, 392, 272, 16));
    assert!(m.present(Target::Seek));
    s.timeline = None;
    show(snap(s, vec![]));
    m.external_changed();
    assert_eq!(m.glass.height(), bare);
}

#[test]
fn a_timeline_without_a_length_shows_no_band_either() {
    let mut s = session(1, Status::Playing);
    if let Some(t) = s.timeline.as_mut() {
        t.end = t.start;
    }
    show(snap(s, vec![]));
    let m = popover(96);
    assert_eq!(m.layout.band.h, 0, "a live stream: no blank band");
    assert_eq!(m.layout.h, 487);
}
