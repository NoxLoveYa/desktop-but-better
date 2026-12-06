use super::*;

/// The design sizes at 100 % (docs/media-player.md 5.2).
const S: Sizes = Sizes {
    pad: 7,
    cover: 20,
    cover_gap: 6,
    text_gap: 8,
    button: 28,
    slider: 0,
    after: 6,
    text_max: 200,
    min_text: 48,
};
/// The same with the volume slider: 64 px of track and its padding.
const WITH_SLIDER: Sizes = Sizes { slider: 78, ..S };
/// The tray chevron beside the item: a 16 px glyph and its padding.
const CHEVRON: i32 = 30;

fn texts(title: i32, artist: i32) -> Texts {
    Texts { title, artist }
}

fn plan(room: i32, cover: bool, t: Texts) -> Option<Plan> {
    fit(room, CHEVRON, &S, cover, t)
}

#[test]
fn the_widest_item_is_330_with_its_gap() {
    // 7 + 20 + 6 + 200 + 7 + 3 * 28 + 6 (the design table).
    let p = plan(1000, true, texts(300, 300)).unwrap();
    assert_eq!(p.reserve(&S), 330);
    assert_eq!(
        (p.title, p.artist, p.buttons),
        (Some(200), None, Buttons::All)
    );
}

#[test]
fn a_title_and_an_artist_that_fit_are_both_whole() {
    let p = plan(1000, true, texts(100, 80)).unwrap();
    assert_eq!((p.title, p.artist), (Some(100), Some(80)));
    assert_eq!(p.width, 14 + 20 + 6 + 188 + 84);
    assert_eq!(p.info_width(&S), 14 + 20 + 6 + 188);
}

#[test]
fn the_drop_order_from_a_wide_bar_to_a_narrow_one() {
    let t = texts(100, 80);
    // What each room gives, widest first: (room, title, artist, buttons, has the item).
    let rung = |room| plan(room, true, t).map(|p| (p.title, p.artist, p.buttons));
    // Whole: 312 wide, 6 after, the chevron beside it.
    assert_eq!(rung(348), Some((Some(100), Some(80), Buttons::All)));
    // The artist is cut first, down to its minimum of 48 ...
    assert_eq!(rung(347), Some((Some(100), Some(79), Buttons::All)));
    assert_eq!(rung(316), Some((Some(100), Some(48), Buttons::All)));
    // ... and then it goes.
    assert_eq!(rung(315), Some((Some(100), None, Buttons::All)));
    assert_eq!(rung(307), Some((Some(100), None, Buttons::All)));
    // The title is cut down to 48 px.
    assert_eq!(rung(260), Some((Some(100), None, Buttons::All)));
    assert_eq!(rung(259), Some((Some(99), None, Buttons::All)));
    assert_eq!(rung(208), Some((Some(48), None, Buttons::All)));
    // Then it goes: cover and three buttons.
    assert_eq!(rung(207), Some((None, None, Buttons::All)));
    assert_eq!(rung(154), Some((None, None, Buttons::All)));
    // Then previous and next go.
    assert_eq!(rung(153), Some((None, None, Buttons::PlayOnly)));
    assert_eq!(rung(98), Some((None, None, Buttons::PlayOnly)));
    // Then the item goes.
    assert_eq!(rung(97), None);
    assert_eq!(rung(0), None);
}

#[test]
fn every_step_down_takes_less_room_and_never_beyond_it() {
    let t = texts(180, 120);
    let mut last = i32::MAX;
    for room in (0..=400).rev() {
        let Some(p) = plan(room, true, t) else {
            // Once it is gone it stays gone.
            assert!(plan(room - 1, true, t).is_none() || room == 0);
            continue;
        };
        assert!(
            p.reserve(&S) + CHEVRON <= room,
            "room {room}: {p:?} leaves no place for the chevron"
        );
        assert!(
            p.width <= last,
            "room {room}: it grew while the room shrank"
        );
        last = p.width;
    }
}

#[test]
fn the_chevron_keeps_its_place_before_the_item_grows() {
    let t = texts(100, 80);
    let with = fit(348, CHEVRON, &S, true, t).unwrap();
    // Without a tray row nothing is kept: the same room gives the same item, with 30 pixels to spare.
    let without = fit(348, 0, &S, true, t).unwrap();
    assert_eq!(with, without);
    let tight = fit(348 - CHEVRON, 0, &S, true, t).unwrap();
    assert_eq!(tight, with);
    assert!(fit(347, CHEVRON, &S, true, t).unwrap().artist < with.artist);
}

#[test]
fn without_a_cover_the_text_starts_after_the_padding() {
    let p = plan(1000, false, texts(100, 80)).unwrap();
    assert!(!p.cover);
    assert_eq!(p.info_width(&S), 14 + 188);
    assert_eq!(p.width, 14 + 188 + 84);
    // Cover off and the text gone: the buttons alone, and no info area.
    let p = plan(CHEVRON + S.after + 84, false, texts(100, 80)).unwrap();
    assert_eq!(
        (p.title, p.buttons, p.info_width(&S)),
        (None, Buttons::All, 0)
    );
    assert_eq!(p.width, 84);
}

#[test]
fn a_session_without_a_title_has_no_text() {
    let p = plan(1000, true, texts(0, 0)).unwrap();
    assert_eq!((p.title, p.artist, p.buttons), (None, None, Buttons::All));
    assert_eq!(p.width, 14 + 20 + 84);
    // An artist without a title is not shown on its own.
    let p = plan(1000, true, texts(0, 50)).unwrap();
    assert_eq!((p.title, p.artist), (None, None));
}

#[test]
fn a_title_that_alone_is_too_long_is_cut_and_has_no_artist() {
    let p = plan(1000, true, texts(500, 80)).unwrap();
    assert_eq!((p.title, p.artist), (Some(200), None));
    // A title just over the budget leaves no room for an artist either.
    let p = plan(1000, true, texts(190, 80)).unwrap();
    assert_eq!((p.title, p.artist), (Some(190), None));
}

fn plan_with_slider(room: i32, t: Texts) -> Option<Plan> {
    fit(room, CHEVRON, &WITH_SLIDER, true, t)
}

#[test]
fn the_slider_follows_the_buttons_when_everything_fits_whole() {
    let t = texts(100, 80);
    // 312 for the item whole, 78 for the slider, 6 after and the chevron beside it.
    let p = plan_with_slider(78 + 312 + 6 + CHEVRON, t).unwrap();
    assert!(p.slider);
    assert_eq!(
        (p.title, p.artist, p.buttons),
        (Some(100), Some(80), Buttons::All)
    );
    assert_eq!(p.width, 312 + 78);
    assert_eq!(p.reserve(&WITH_SLIDER), 312 + 78 + 6);
}

#[test]
fn the_slider_is_the_first_thing_dropped_before_the_artist_is_cut() {
    let t = texts(100, 80);
    let whole = plan(1000, true, t).unwrap();
    // One pixel short of the slider: the slider is gone and the text is whole, as without the setting.
    let short = plan_with_slider(78 + 312 + 6 + CHEVRON - 1, t).unwrap();
    assert!(!short.slider);
    assert_eq!(short, whole);
    // Down to the room the item needs whole, nothing else changes; then the artist is cut as before.
    assert_eq!(plan_with_slider(312 + 6 + CHEVRON, t), Some(whole));
    assert_eq!(plan_with_slider(347, t), plan(347, true, t));
    for room in 0..=500 {
        let (a, b) = (plan_with_slider(room, t), plan(room, true, t));
        assert_eq!(
            a.map(|p| Plan {
                slider: false,
                width: p.width - if p.slider { 78 } else { 0 },
                ..p
            }),
            b,
            "room {room}: only the slider differs"
        );
    }
}

#[test]
fn a_session_without_text_keeps_its_slider_after_the_buttons() {
    let p = plan_with_slider(1000, texts(0, 0)).unwrap();
    assert!(p.slider);
    assert_eq!(p.width, 14 + 20 + 84 + 78);
    // The buttons alone, the cover or not, never carry it when there is only room for them.
    assert!(
        !plan_with_slider(CHEVRON + 6 + 14 + 20 + 84 + 77, texts(0, 0))
            .unwrap()
            .slider
    );
}

#[test]
fn no_slider_is_laid_out_when_none_is_wanted() {
    let p = plan(1000, true, texts(100, 80)).unwrap();
    assert!(!p.slider);
    assert_eq!(p.width, 312);
}

#[test]
fn the_slider_never_takes_more_than_the_room() {
    let t = texts(180, 120);
    for room in 0..=700 {
        if let Some(p) = plan_with_slider(room, t) {
            assert!(
                p.reserve(&WITH_SLIDER) + CHEVRON <= room,
                "room {room}: {p:?} leaves no place for the chevron"
            );
        }
    }
}
