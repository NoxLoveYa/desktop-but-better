//! What the paint reads from the popover's state: the plates, the seek band and the hit tests under the glass's origin.

use dbb_glass::Fill;

use super::super::ease::FADE_MS;
use super::super::paint::Ink;
use super::*;
use crate::menu::style::Palette;

fn palette() -> Palette {
    Palette {
        text: [1.0, 1.0, 1.0, 0.92],
        dim: [1.0, 1.0, 1.0, 0.55],
        disabled: [1.0, 1.0, 1.0, 0.35],
        plate: [1.0, 1.0, 1.0, 0.17],
        plate_pressed: [1.0, 1.0, 1.0, 0.27],
        plate_text: [1.0, 1.0, 1.0, 0.95],
        separator: [1.0, 1.0, 1.0, 0.16],
    }
}

/// The ink of a paint of `m` with the glass at (`ox`, `oy`) in the window, as `paint_all` builds it.
fn ink(m: &Media, ox: f32, oy: f32) -> Ink {
    Ink {
        origin: [ox, oy],
        pal: palette(),
        plated: m.plated(),
        accent: [0.0, 0.5, 1.0, 1.0],
    }
}

fn move_to(m: &mut Media, r: IRect) {
    let (x, y) = centre(m, r);
    m.event(Event::MouseMove { x, y });
}

fn solid_of(fill: Fill) -> [f32; 4] {
    match fill {
        Fill::Solid(c) => c,
        other => panic!("not a solid fill: {other:?}"),
    }
}

#[test]
fn the_band_the_layout_reserves_is_the_band_the_paint_has_ticks_for() {
    let mut no_length = session(1, Status::Playing);
    if let Some(t) = no_length.timeline.as_mut() {
        t.end = t.start;
    }
    let mut none = session(1, Status::Playing);
    none.timeline = None;
    for (s, band) in [
        (session(1, Status::Playing), true),
        (session(1, Status::Paused), true),
        (no_length, false),
        (none, false),
    ] {
        show(snap(s, vec![]));
        let m = popover(96);
        assert_eq!(m.layout.band.h > 0, band, "the layout");
        assert_eq!(
            m.shown_ticks().is_some(),
            band,
            "what is drawn matches what is reserved"
        );
    }
}

#[test]
fn the_play_button_rests_on_a_plate_and_the_hover_plate_takes_its_place() {
    for (dpi, ox, oy) in [(96, 12.0, 12.0), (144, 18.0, 18.0)] {
        show(snap(session(1, Status::Playing), vec![]));
        let mut m = opened(dpi);
        let play = m.layout.play;
        let (lit, rest) = m.plate_quads(ink(&m, ox, oy));
        assert!(lit.is_none(), "nothing lit at rest");
        let rest = rest.expect("the resting plate");
        assert_eq!(
            rest.rect,
            play.shifted([ox, oy]),
            "on the button, in the window"
        );
        assert_eq!(rest.radius, play.w as f32 / 2.0, "a circle");
        let colour = solid_of(rest.fill);
        assert!(
            (colour[3] - 0.92 * 0.11).abs() < 0.001,
            "11 % of the ink: {colour:?}"
        );

        // The pointer reaches the button: the hover plate, the resting one steps aside.
        set_clock(1000, BASE);
        move_to(&mut m, play);
        let (lit, rest) = m.plate_quads(ink(&m, ox, oy));
        assert!(rest.is_none());
        let lit = lit.expect("the hover plate");
        assert_eq!(lit.rect, play.shifted([ox, oy]));
        assert_eq!(solid_of(lit.fill), palette().plate);
        assert_eq!(lit.opacity, 0.0, "it fades in from nothing");
        set_clock(1000 + FADE_MS / 2, BASE);
        let (lit, _) = m.plate_quads(ink(&m, ox, oy));
        let half = lit.expect("still there").opacity;
        assert!(half > 0.0 && half < 1.0, "{half}");
        set_clock(1000 + FADE_MS, BASE);
        let (lit, _) = m.plate_quads(ink(&m, ox, oy));
        assert_eq!(lit.expect("there").opacity, 1.0);

        // Pressed: the stronger plate at full opacity.
        let (x, y) = centre(&m, play);
        press(&mut m, x, y);
        let (lit, _) = m.plate_quads(ink(&m, ox, oy));
        let lit = lit.expect("the pressed plate");
        assert_eq!(solid_of(lit.fill), palette().plate_pressed);
        assert_eq!(lit.opacity, 1.0);
    }
}

#[test]
fn a_disabled_play_button_has_no_resting_plate() {
    let mut s = session(1, Status::Playing);
    s.controls = dbb_win::media::Controls::NEXT;
    show(snap(s, vec![]));
    let m = opened(96);
    assert!(!m.enabled(Target::Play));
    let (lit, rest) = m.plate_quads(ink(&m, 0.0, 0.0));
    assert!(lit.is_none() && rest.is_none());
}

#[test]
fn the_pointer_is_tested_against_the_glass_not_the_window() {
    for dpi in [96, 144] {
        show(snap(session(1, Status::Playing), vec![]));
        let m = opened(dpi);
        let l = &m.layout;
        for (t, r) in [
            (Target::Previous, l.previous),
            (Target::Play, l.play),
            (Target::Next, l.next),
        ] {
            let (x, y) = centre(&m, r);
            assert_eq!(m.hit(x, y), Some(t), "centre of {t:?} at {dpi}");
            let (left, _) = at(&m, r.x, r.y + r.h / 2);
            assert_ne!(m.hit(left, y), None, "the first column of {t:?}");
            assert_eq!(m.hit(left - 1, y), None, "one column left of {t:?}");
            let (right, _) = at(&m, r.x + r.w - 1, r.y);
            assert_ne!(m.hit(right, y), None, "the last column of {t:?}");
            assert_eq!(m.hit(right + 1, y), None, "one column right of {t:?}");
        }
    }
}

#[test]
fn the_content_starts_at_the_inset_at_every_scale() {
    for dpi in [96, 120, 144, 192] {
        let l = Layout::new(dpi, Shape::default());
        let inset = crate::menu::style::px(14, dpi);
        for (name, x) in [
            ("icon", l.icon.x),
            ("cover", l.cover.x),
            ("title", l.title.x),
            ("artist", l.artist.x),
            ("album", l.album.x),
            ("band", l.band.x),
            ("mute", l.mute.x),
        ] {
            assert_eq!(x, inset, "{name} at {dpi} dpi");
        }
        // Each box is rounded on its own at a scale like 125 %: a pixel is the rounding.
        let right = l.w - (l.cover.x + l.cover.w);
        assert!((right - inset).abs() <= 1, "centred in the glass: {right}");
    }
}
