use super::super::ease::{Fade, FADE_MS, FRAME_MS};
use super::super::paint::Ink;
use super::*;
use crate::menu::style::Palette;
use crate::popover::VK_TAB;
use crate::popup::TimerRequest;
use dbb_win::media::Controls;

/// A player like Arc's: play, toggle and seek; previous and next are not enabled.
fn arc_like() -> Session {
    let mut s = session(1, Status::Paused);
    s.controls = Controls::PLAY | Controls::PAUSE | Controls::TOGGLE | Controls::SEEK;
    s.timeline = None;
    s
}

fn move_to(m: &mut Media, r: IRect) -> Reply {
    let (x, y) = centre(m, r);
    m.event(Event::MouseMove { x, y })
}

#[test]
fn a_disabled_button_has_no_hover_no_plate_and_no_press() {
    show(snap(arc_like(), vec![]));
    let mut m = opened(96);
    assert!(!m.enabled(Target::Previous) && !m.enabled(Target::Next));
    assert!(m.enabled(Target::Play));
    for r in [m.layout.previous, m.layout.next] {
        let reply = move_to(&mut m, r);
        assert!(!reply.redraw, "nothing changes under the pointer");
        assert_eq!(m.hover, None);
        assert_eq!(m.plated(), None, "no plate");
        let (x, y) = centre(&m, r);
        assert!(!press(&mut m, x, y).redraw);
        assert_eq!(m.pressed, None, "no press");
        release(&mut m, x, y);
    }
    assert!(acts().is_empty(), "no command went out");
    // Tab skips them too.
    m.focus = Some(Target::Play);
    key(&mut m, VK_TAB);
    assert_ne!(m.focus, Some(Target::Next));
}

#[test]
fn an_enabled_button_lights_under_the_pointer_and_is_pressed_on_the_press() {
    show(snap(arc_like(), vec![]));
    let mut m = opened(96);
    let r = m.layout.play;
    assert_eq!(
        m.plated(),
        None,
        "at rest: the resting plate, not the hover one"
    );
    assert!(move_to(&mut m, r).redraw);
    assert_eq!(m.plated(), Some(Target::Play));
    let (x, y) = centre(&m, r);
    assert!(press(&mut m, x, y).redraw);
    assert_eq!(m.pressed, Some(Target::Play));
    assert_eq!(m.plated(), Some(Target::Play));
    release(&mut m, x, y);
    assert_eq!(acts(), [command(Command::PlayPause)]);
    assert_eq!(m.pressed, None);
}

#[test]
fn the_seek_bar_and_the_slider_draw_a_knob_not_a_plate() {
    let mut s = session(1, Status::Playing);
    s.timeline = session(1, Status::Playing).timeline;
    show(with_level(snap(s, vec![]), level(0.5, false)));
    let mut m = opened(96);
    for (t, r) in [
        (Target::Seek, m.layout.band),
        (Target::Volume, m.layout.slider),
    ] {
        move_to(&mut m, r);
        assert_eq!(m.hover, Some(t));
        assert_eq!(m.plated(), None, "{t:?}");
    }
}

#[test]
fn the_open_row_gets_the_same_plate() {
    show(snap(arc_like(), vec![]));
    let mut m = opened(96);
    let r = m.layout.open;
    move_to(&mut m, r);
    assert_eq!(m.plated(), Some(Target::Open));
}

#[test]
fn the_plate_fades_in_over_a_short_time_one_frame_at_a_time() {
    show(snap(arc_like(), vec![]));
    let mut m = opened(96);
    set_clock(1000, BASE);
    let r = m.layout.play;
    let reply = move_to(&mut m, r);
    assert_eq!(
        reply.timer,
        TimerRequest::Arm(FRAME_MS),
        "the frames need the timer"
    );
    let fade = m.fade.expect("the fade started");
    assert_eq!((fade.target, fade.since), (Target::Play, 1000));
    assert_eq!(fade.opacity(1000), 0.0);
    // A frame in the middle: the plate is partly there and the next frame is asked for.
    set_clock(1000 + FADE_MS / 2, BASE);
    let reply = m.event(Event::Timer);
    assert!(reply.redraw);
    assert_eq!(reply.timer, TimerRequest::Arm(FRAME_MS));
    assert!(
        acts().is_empty(),
        "a frame of a fade is not a tick of the timeline"
    );
    // Done: the timer is let go (a paused player has no tick).
    set_clock(1000 + FADE_MS + 5, BASE);
    let reply = m.event(Event::Timer);
    assert_eq!(reply.timer, TimerRequest::Cancel);
    assert!(!m.armed);
}

#[test]
fn a_still_pointer_costs_nothing_and_leaving_ends_the_fade() {
    show(snap(arc_like(), vec![]));
    let mut m = opened(96);
    set_clock(1000, BASE);
    let r = m.layout.play;
    move_to(&mut m, r);
    // Moving inside the same button changes nothing: no new fade, no timer.
    let (x, y) = centre(&m, r);
    let reply = m.event(Event::MouseMove { x: x + 3, y });
    assert_eq!(reply, Reply::IDLE);
    // Leaving: no plate, no fade.
    let reply = m.event(Event::MouseMove { x: 1, y: 1 });
    assert!(reply.redraw);
    assert_eq!(m.plated(), None);
    assert_eq!(m.fade, None);
}

#[test]
fn the_fade_rises_to_one_and_ends() {
    let f = Fade {
        target: Target::Play,
        since: 100,
    };
    assert_eq!(f.opacity(100), 0.0);
    assert_eq!(f.opacity(100 + FADE_MS), 1.0);
    assert_eq!(f.opacity(10_000), 1.0);
    let mut last = 0.0;
    for step in 0..=11 {
        let o = f.opacity(100 + step * 10);
        assert!(o >= last, "never goes back");
        last = o;
    }
    assert!(f.active(100) && f.active(100 + FADE_MS - 1) && !f.active(100 + FADE_MS));
    assert_eq!(f.opacity(50), 0.0, "a clock that went back");
}

#[test]
fn a_disabled_glyph_is_dimmer_than_an_enabled_one() {
    let pal = Palette {
        text: [1.0, 1.0, 1.0, 0.92],
        dim: [1.0, 1.0, 1.0, 0.55],
        disabled: [1.0, 1.0, 1.0, 0.35],
        plate: [1.0, 1.0, 1.0, 0.17],
        plate_pressed: [1.0, 1.0, 1.0, 0.27],
        plate_text: [1.0, 1.0, 1.0, 0.95],
        separator: [1.0, 1.0, 1.0, 0.16],
    };
    let ink = Ink {
        origin: [0.0, 0.0],
        pal,
        plated: None,
        accent: [0.0, 0.5, 1.0, 1.0],
    };
    let off = ink.glyph(Target::Previous, false, true)[3];
    assert!((off - 0.30).abs() < 0.01, "about 30 %: {off}");
    assert_eq!(ink.glyph(Target::Play, true, true)[3], 0.92);
    // High contrast keeps the system's gray as it is.
    let hc = Ink {
        pal: Palette {
            disabled: [0.5, 0.5, 0.5, 1.0],
            ..pal
        },
        ..ink
    };
    assert_eq!(
        hc.glyph(Target::Previous, false, true),
        [0.5, 0.5, 0.5, 1.0]
    );
}
