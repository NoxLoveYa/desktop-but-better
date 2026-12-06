//! Tests of the media item's volume slider and of the divider between the item and the tray row.

use dbb_config::ItemBackground;

use super::media::{level, with_media};
use super::*;
use crate::top_bar::media_row::MediaInputs;

/// 10 characters of title (70 px) and 9 of artist (63 px) in the fake measure, with the slider wanted.
fn song(volume: bool) -> MediaInputs {
    MediaInputs {
        title: "Song title".into(),
        artist: Some("Some band".into()),
        cover: true,
        playing: true,
        prev: true,
        play: true,
        next: true,
        volume,
    }
}

fn with_slider(width: i32) -> Inputs {
    Inputs {
        window_w: width,
        media: Some(song(true)),
        tray: row(2, false),
        ..all_on()
    }
}

#[test]
fn the_slider_follows_the_next_button_inside_the_item() {
    let f = frame(&with_slider(1920));
    let m = f.media.as_ref().expect("an item on a wide bar");
    let s = m.slider.expect("room for the slider");
    let (next, area) = (
        f.area(Item::MediaNext).unwrap(),
        f.area(Item::MediaVolume).unwrap(),
    );
    // The plate (also the click and hover area) touches the next button and ends the item: 64 px of track and a padding
    // of 7 on each side.
    assert_eq!(s.plate, area);
    assert_eq!(s.plate.left, next.right);
    assert_eq!(s.plate.right, m.island.right);
    assert_eq!(s.plate.width(), 64 + 14);
    assert_eq!((s.plate.top, s.plate.bottom), (2, 35));
    // The whole item is as wide as without the slider plus the slider's plate.
    let without = frame(&Inputs {
        media: Some(song(false)),
        ..with_slider(1920)
    });
    assert_eq!(m.island.width(), without.media.unwrap().island.width() + 78);
    // The track is 64 px long, 4 px thick and centred vertically; the knob is 12 px and fits the plate at both ends.
    assert_eq!(s.track.width(), 64);
    assert_eq!(s.track.left, s.plate.left + 7);
    assert_eq!(s.track.height(), 4);
    assert_eq!((s.track.top + s.track.bottom) / 2, 37 / 2);
    assert_eq!(s.knob, 12);
    assert!(s.track.left - s.knob / 2 >= s.plate.left);
    assert!(s.track.right + s.knob / 2 <= s.plate.right);
    // The pointer finds it.
    assert_eq!(
        f.item_at(s.track.left + 20, 18),
        Some(Item::MediaVolume),
        "the track is the slider's"
    );
}

#[test]
fn the_slider_scales_with_the_bar() {
    let f = frame(&Inputs {
        dpi: 72,
        strip_h: 28,
        ..with_slider(1920)
    });
    let s = f.media.unwrap().slider.expect("room");
    // 64 design px at 75 %.
    assert_eq!(s.track.width(), 48);
    assert_eq!(s.plate.width(), 48 + 2 * scale(7, 72));
}

#[test]
fn no_slider_when_it_is_not_wanted() {
    let f = frame(&Inputs {
        media: Some(song(false)),
        ..with_slider(1920)
    });
    assert!(f.media.unwrap().slider.is_none());
    assert!(f.area(Item::MediaVolume).is_none());
    // No item, no slider.
    let none = frame(&Inputs {
        media: None,
        ..with_slider(1920)
    });
    assert!(none.media.is_none() && none.area(Item::MediaVolume).is_none());
}

#[test]
fn the_slider_is_the_first_thing_dropped_on_a_narrower_bar() {
    let mut gone_at = None;
    let mut last_had = true;
    for w in (200..=1920).rev() {
        let f = frame(&with_slider(w));
        let Some(m) = f.media.as_ref() else { break };
        let has = m.slider.is_some();
        assert!(last_had || !has, "width {w}: the slider came back");
        last_had = has;
        assert_eq!(has, f.area(Item::MediaVolume).is_some(), "width {w}");
        if !has && gone_at.is_none() {
            gone_at = Some(w);
            // The text is whole where the slider goes: nothing else was cut for it.
            assert_eq!(level(&f), 5, "width {w}");
        }
        if level(&f) < 5 {
            assert!(!has, "width {w}: a cut item carries no slider");
        }
    }
    assert!(gone_at.is_some(), "some width drops it");
}

#[test]
fn the_item_with_and_without_the_slider_is_the_same_below_its_room() {
    for w in 200..=1920 {
        let (a, b) = (frame(&with_slider(w)), frame(&with_media(w)));
        if a.media.as_ref().is_some_and(|m| m.slider.is_none()) {
            assert_eq!(a.media, b.media, "width {w}");
            assert_eq!(a.areas, b.areas, "width {w}");
        }
    }
}

#[test]
fn the_divider_stands_between_the_item_and_the_tray_row() {
    let f = frame(&with_slider(1920));
    let m = f.media.as_ref().unwrap();
    let d = m.divider.expect("a divider with both on the bar");
    let tray = f.area(Item::Tray).unwrap();
    // In the middle of the 6 px gap, 1 px wide, a share of the strip tall and centred.
    assert_eq!(d.left, m.island.right + 3);
    assert_eq!(d.width(), 1);
    assert!(d.right <= tray.left);
    assert_eq!(d.height(), 37 * 3 / 5);
    assert_eq!(d.top, (37 - d.height()) / 2);
    // It is no click or hover area.
    assert!(f.areas.iter().all(|a| a.rect != d));
    assert_eq!(f.item_at(d.left, 18), None);
    // Expanded, it stands before the first icon: the icons come out between the divider and the chevron.
    let open = frame(&Inputs {
        tray: row(3, true),
        ..with_slider(1920)
    });
    let (m, first) = (open.media.unwrap(), open.area(Item::TrayIcon(0)).unwrap());
    assert!(m.divider.unwrap().right <= first.left);
    assert_eq!(m.divider.unwrap().left, m.island.right + 3);
}

#[test]
fn the_divider_needs_both_the_item_and_the_tray_row() {
    // No tray row: the item is followed by the speaker, no divider.
    let no_row = frame(&Inputs {
        tray: None,
        ..with_slider(1920)
    });
    assert!(no_row.media.unwrap().divider.is_none());
    // No item: nothing to divide (the frame has no divider anywhere).
    let no_item = frame(&Inputs {
        media: None,
        ..with_slider(1920)
    });
    assert!(no_item.media.is_none() && no_item.tray.is_some());
    // A bar too narrow for both keeps neither a divider without its item, nor one without its chevron.
    for w in 200..=1920 {
        let f = frame(&with_slider(w));
        if let Some(m) = f.media {
            assert_eq!(m.divider.is_some(), f.tray.is_some(), "width {w}");
        }
    }
}

#[test]
fn shifting_the_item_moves_the_slider_and_the_divider_with_it() {
    let f = frame(&with_slider(1920));
    let g = f.media_shifted(-25);
    let (m, n) = (f.media.unwrap(), g.media.unwrap());
    let by = |a: Rect, b: Rect| (b.left - a.left, b.right - a.right);
    let (s, t) = (m.slider.unwrap(), n.slider.unwrap());
    assert_eq!(by(s.plate, t.plate), (-25, -25));
    assert_eq!(by(s.track, t.track), (-25, -25));
    assert_eq!((s.track.top, s.knob), (t.track.top, t.knob));
    assert_eq!(by(m.divider.unwrap(), n.divider.unwrap()), (-25, -25));
    assert_eq!(by(m.island, n.island), (-25, -25));
    assert_eq!(
        by(
            f.area(Item::MediaVolume).unwrap(),
            g.area(Item::MediaVolume).unwrap()
        ),
        (-25, -25)
    );
    // The gap between the item's end and the divider stays; the tray row stays where it is.
    assert_eq!(n.divider.unwrap().left - n.island.right, 3);
    assert_eq!(f.area(Item::Tray), g.area(Item::Tray));
    // Areas stay left to right, and a shift of nothing is the frame itself.
    assert!(g.areas.windows(2).all(|p| p[0].rect.left <= p[1].rect.left));
    assert_eq!(f.media_shifted(0), f);
}

#[test]
fn the_island_plate_covers_the_slider() {
    let b = ItemBackground {
        media: true,
        ..ItemBackground::default()
    };
    assert!(has_plate(&b, Item::MediaVolume));
    assert!(!has_plate(&ItemBackground::default(), Item::MediaVolume));
    let f = frame(&with_slider(1920));
    let pieces = plates(&f, &b, 37, 96);
    assert_eq!(pieces.len(), 1, "one island, no plate for the slider");
    let island = f.media.unwrap().island;
    assert_eq!(pieces[0].1.rect.right, island.right - 3);
}
