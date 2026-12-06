//! Tests of the media item: its place in the right group, what it gives up on a narrow bar, and its plate.

use dbb_config::ItemBackground;

use super::*;
use crate::top_bar::media_row::MediaInputs;

/// 10 characters of title (70 px) and 9 of artist (63 px) in the fake measure.
fn song() -> MediaInputs {
    MediaInputs {
        title: "Song title".into(),
        artist: Some("Some band".into()),
        cover: true,
        playing: true,
        prev: true,
        play: true,
        next: true,
        volume: false,
    }
}

pub(super) fn with_media(width: i32) -> Inputs {
    Inputs {
        window_w: width,
        media: Some(song()),
        tray: row(2, false),
        ..all_on()
    }
}

/// How much of the item a frame keeps, from the most (5) to the least (0); -1: no item.
pub(super) fn level(f: &Frame) -> i32 {
    let Some(m) = &f.media else { return -1 };
    let cut = |l: &Label| l.style.max_width.is_some();
    match (&f.media_title, &f.media_artist) {
        (Some(_), Some(a)) if !cut(a) => 5,
        (Some(_), Some(_)) => 4,
        (Some(t), None) if !cut(t) => 3,
        (Some(_), None) => 2,
        (None, _) if m.prev.is_some() => 1,
        (None, _) => 0,
    }
}

#[test]
fn the_item_is_the_innermost_of_the_right_group_left_of_the_tray_row() {
    let f = frame(&with_media(1920));
    let m = f.media.as_ref().expect("an item on a wide bar");
    let (clock, tray, speaker) = (
        f.area(Item::Clock).unwrap(),
        f.area(Item::Tray).unwrap(),
        f.area(Item::Volume).unwrap(),
    );
    // Right of the clock, 6 px (the item's gap) before the chevron, and the chevron against the speaker.
    assert!(m.island.left > clock.right);
    assert_eq!(tray.left - m.island.right, 6);
    assert_eq!(tray.right, speaker.left);
    // Whole title and artist: 7 + 20 + 6 + 70 + 8 + 63 + 7 + 3 * 28.
    assert_eq!(m.island.width(), 7 + 20 + 6 + 70 + 8 + 63 + 7 + 84);
    // Cover, title, artist, then the three buttons, left to right.
    let (title, artist) = (
        f.media_title.as_ref().unwrap(),
        f.media_artist.as_ref().unwrap(),
    );
    let cover = m.cover.unwrap();
    assert_eq!((cover.width(), cover.height()), (20, 20));
    assert_eq!(cover.left, m.island.left + 7);
    assert_eq!(title.origin[0] as i32 + TEXT_PAD, cover.right + 6);
    assert_eq!(artist.origin[0] as i32 + TEXT_PAD, ink_end(title) + 8);
    assert_eq!(artist.opacity, crate::top_bar::style::TITLE_OPACITY);
    let (info, prev, play, next) = (
        f.area(Item::MediaInfo).unwrap(),
        f.area(Item::MediaPrev).unwrap(),
        f.area(Item::MediaPlay).unwrap(),
        f.area(Item::MediaNext).unwrap(),
    );
    assert_eq!(info.left, m.island.left);
    assert_eq!(info.right, prev.left);
    assert_eq!(
        (prev.width(), play.left, next.left),
        (28, prev.right, play.right)
    );
    assert_eq!(next.right, m.island.right);
    // A glyph of 14 px in the middle of each plate, the plates as tall as every item's.
    assert_eq!(m.play.width(), 14);
    assert_eq!(m.play.left, play.left + 7);
    assert_eq!((info.top, info.bottom), (2, 35));
    assert_eq!(m.play_glyph, Glyph::MediaPause);
}

#[test]
fn the_tray_row_stays_where_it_is_with_or_without_the_item() {
    let with = frame(&with_media(1920));
    let without = frame(&Inputs {
        media: None,
        ..with_media(1920)
    });
    assert!(without.media.is_none() && without.area(Item::MediaInfo).is_none());
    assert_eq!(with.tray, without.tray);
    assert_eq!(with.volume, without.volume);
    // Expanded: the icons grow left from the chevron and the item is left of them, so the row's slide never meets it.
    let open = frame(&Inputs {
        tray: row(3, true),
        ..with_media(1920)
    });
    let island = open.media.unwrap().island;
    assert_eq!(open.tray_icons.len(), 3);
    let first = open.tray_icons.iter().map(|r| r.left).min().unwrap();
    assert_eq!(open.area(Item::TrayIcon(0)).unwrap().left - island.right, 6);
    assert!(island.right < first);
    assert_eq!(
        open.tray, with.tray,
        "the chevron does not move when the row opens"
    );
}

#[test]
fn it_is_never_within_12_px_of_the_clock() {
    for w in (260..=1920).step_by(10) {
        let f = frame(&with_media(w));
        let (Some(m), Some(clock)) = (&f.media, f.area(Item::Clock)) else {
            continue;
        };
        assert!(
            m.island.left - clock.right >= 12,
            "width {w}: the item is {} px from the clock",
            m.island.left - clock.right
        );
    }
    // Where the clock is the limit, the item reaches that limit and no further.
    let tight = (400..700).map(|w| frame(&with_media(w))).find(|f| {
        f.media
            .as_ref()
            .is_some_and(|m| m.island.left - f.area(Item::Clock).unwrap().right < 20)
    });
    assert!(tight.is_some(), "some width sits at the limit");
}

#[test]
fn from_a_wide_bar_to_a_narrow_one_the_artist_goes_before_the_title_and_the_item_before_the_chevron(
) {
    let mut last = i32::MAX;
    let mut seen = [false; 7];
    for w in (200..=1920).rev() {
        let f = frame(&with_media(w));
        let l = level(&f);
        assert!(
            l <= last,
            "width {w}: level {l} after {last}: the item grew while the bar shrank"
        );
        last = l;
        seen[(l + 1) as usize] = true;
        // The artist is never shown beside a cut title, and nothing is shown of the text without the title.
        if f.media_artist.is_some() {
            assert!(
                f.media_title
                    .as_ref()
                    .is_some_and(|t| t.style.max_width.is_none()),
                "width {w}"
            );
        }
        // The chevron is the last of the row to go: while the item is there the chevron is there too.
        if f.media.is_some() {
            assert!(f.tray.is_some(), "width {w}: an item without its chevron");
        }
        // The title is never narrower than 48 px of ink.
        if let Some(t) = &f.media_title {
            assert!(
                t.style
                    .max_width
                    .is_none_or(|m| m as i32 - 2 * TEXT_PAD >= 48),
                "width {w}"
            );
        }
    }
    assert!(seen[0], "some width has no item at all");
    assert!(
        seen[1..].iter().all(|s| *s),
        "every level shows on some width: {seen:?}"
    );
}

#[test]
fn the_tray_icons_yield_before_the_item_does() {
    // The room the item needs whole (7 + 20 + 6 + 141 + 7 + 84 + 6 = 271) and the chevron beside it is kept; the icons go
    // into "more" first.
    let wide = frame(&Inputs {
        tray: row(9, true),
        ..with_media(1700)
    });
    let narrower = frame(&Inputs {
        tray: row(9, true),
        ..with_media(1300)
    });
    assert_eq!(level(&wide), 5);
    assert_eq!(wide.tray_icons.len(), 9);
    assert_eq!(
        level(&narrower),
        5,
        "the item keeps its level while the icons give way"
    );
    assert!(narrower.tray_icons.len() < 9 && narrower.tray_more.is_some());
    assert!(narrower.tray.is_some());
}

#[test]
fn a_disabled_button_is_under_no_pointer() {
    let f = frame(&Inputs {
        media: Some(MediaInputs {
            prev: false,
            ..song()
        }),
        ..with_media(1920)
    });
    let prev = f.area(Item::MediaPrev).expect("still on the bar");
    assert_eq!(f.item_at(prev.left + 5, 18), None);
    let play = f.area(Item::MediaPlay).unwrap();
    assert_eq!(f.item_at(play.left + 5, 18), Some(Item::MediaPlay));
    assert_eq!(f.media.unwrap().on, [false, true, true]);
}

#[test]
fn the_setting_for_the_cover_and_the_artist_shape_the_item() {
    let bare = frame(&Inputs {
        media: Some(MediaInputs {
            cover: false,
            artist: None,
            playing: false,
            ..song()
        }),
        ..with_media(1920)
    });
    let m = bare.media.unwrap();
    assert!(m.cover.is_none() && bare.media_artist.is_none());
    // The text starts after the padding alone.
    let t = bare.media_title.unwrap();
    assert_eq!(t.origin[0] as i32 + TEXT_PAD, m.island.left + 7);
    assert_eq!(m.island.width(), 7 + 70 + 7 + 84);
    assert_eq!(m.play_glyph, Glyph::MediaPlay);
}

#[test]
fn an_item_that_does_not_fit_is_not_there_and_the_row_keeps_the_room() {
    let f = frame(&Inputs {
        media: Some(song()),
        tray: row(2, false),
        ..inputs()
    });
    // The bar is wide: with no status item the item is alone before the chevron.
    assert!(f.media.is_some());
    let narrow = frame(&Inputs {
        window_w: 320,
        media: Some(song()),
        tray: row(2, false),
        ..all_on()
    });
    assert!(
        narrow.media.is_none() && narrow.media_title.is_none() && narrow.media_artist.is_none()
    );
    assert!(narrow.area(Item::MediaPlay).is_none());
}

fn only_media() -> ItemBackground {
    ItemBackground {
        media: true,
        ..ItemBackground::default()
    }
}

#[test]
fn the_plate_of_the_item_is_one_island_under_all_four_parts() {
    let b = only_media();
    for item in [
        Item::MediaInfo,
        Item::MediaPrev,
        Item::MediaPlay,
        Item::MediaNext,
    ] {
        assert!(has_plate(&b, item), "{item:?}");
        assert!(!has_plate(&ItemBackground::default(), item), "{item:?}");
        assert!(!has_plate(
            &ItemBackground {
                media: false,
                ..only_media()
            },
            item
        ));
    }
    let f = frame(&with_media(1920));
    let pieces = plates(&f, &b, 37, 96);
    assert_eq!(pieces.len(), 1, "one island, not a plate per part");
    let (item, piece) = &pieces[0];
    assert_eq!(*item, Item::MediaInfo);
    // Drawn in by half the padding (3 px) on both sides; the height of every plate.
    let island = f.media.unwrap().island;
    assert_eq!(piece.rect.left, island.left + 3);
    assert_eq!(piece.rect.right, island.right - 3);
    assert_eq!((piece.rect.top, piece.rect.bottom), (2, 35));
    assert_eq!(piece.radius, piece.rect.height() / 2);
    // Off: no piece. And no item: no piece.
    assert!(plates(&f, &ItemBackground::default(), 37, 96).is_empty());
    let none = frame(&Inputs {
        media: None,
        ..with_media(1920)
    });
    assert!(plates(&none, &b, 37, 96).is_empty());
}

#[test]
fn the_island_goes_with_the_other_plates_left_to_right() {
    let all = ItemBackground {
        media: true,
        volume: true,
        bell: true,
        clock: true,
        ..ItemBackground::default()
    };
    let f = frame(&with_media(1920));
    let pieces = plates(&f, &all, 37, 96);
    let items: Vec<Item> = pieces.iter().map(|(i, _)| *i).collect();
    assert_eq!(
        items,
        [Item::Clock, Item::MediaInfo, Item::Volume, Item::Bell]
    );
}

#[test]
fn shifting_the_item_moves_its_parts_and_nothing_else() {
    let f = frame(&with_media(1920));
    let g = f.media_shifted(-25);
    let (m, n) = (f.media.unwrap(), g.media.unwrap());
    let by = |a: Rect, b: Rect| (b.left - a.left, b.right - a.right);
    assert_eq!(by(m.island, n.island), (-25, -25));
    assert_eq!(by(m.cover.unwrap(), n.cover.unwrap()), (-25, -25));
    assert_eq!(by(m.play, n.play), (-25, -25));
    assert_eq!(by(m.prev.unwrap(), n.prev.unwrap()), (-25, -25));
    assert_eq!(by(m.next.unwrap(), n.next.unwrap()), (-25, -25));
    let title = |f: &Frame| f.media_title.as_ref().unwrap().origin[0];
    assert_eq!(title(&g), title(&f) - 25.0);
    for item in [
        Item::MediaInfo,
        Item::MediaPrev,
        Item::MediaPlay,
        Item::MediaNext,
    ] {
        assert_eq!(by(f.area(item).unwrap(), g.area(item).unwrap()), (-25, -25));
    }
    // The rest of the bar stays: the clock, the left text, the tray row and the status items; areas stay left to right.
    for item in [
        Item::Logo,
        Item::Clock,
        Item::Tray,
        Item::Volume,
        Item::Bell,
    ] {
        assert_eq!(f.area(item), g.area(item), "{item:?}");
    }
    assert_eq!(
        (&f.clock, &f.tray_icons, f.tray),
        (&g.clock, &g.tray_icons, g.tray)
    );
    assert!(g.areas.windows(2).all(|w| w[0].rect.left <= w[1].rect.left));
    // No shift, no change.
    assert_eq!(f.media_shifted(0), f);
}
