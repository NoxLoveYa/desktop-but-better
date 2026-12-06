use super::*;
use crate::popover::VK_ESCAPE;

#[test]
fn the_transport_buttons_act_on_the_shown_player() {
    let mut m = playing_alone();
    for (r, want) in [
        (m.layout.play, Command::PlayPause),
        (m.layout.previous, Command::Previous),
        (m.layout.next, Command::Next),
        (m.layout.shuffle, Command::Shuffle(true)),
        (m.layout.repeat, Command::Repeat(Repeat::List)),
    ] {
        let reply = click(&mut m, r);
        assert!(reply.redraw && !reply.close);
        assert_eq!(acts(), [command(want)], "{r:?}");
    }
}

#[test]
fn hit_testing_finds_the_control_under_the_pointer() {
    let m = playing_alone();
    let at_box = |r: IRect| {
        let (x, y) = centre(&m, r);
        m.hit(x, y)
    };
    assert_eq!(at_box(m.layout.band), Some(Target::Seek));
    assert_eq!(at_box(m.layout.shuffle), Some(Target::Shuffle));
    assert_eq!(at_box(m.layout.previous), Some(Target::Previous));
    assert_eq!(at_box(m.layout.play), Some(Target::Play));
    assert_eq!(at_box(m.layout.next), Some(Target::Next));
    assert_eq!(at_box(m.layout.repeat), Some(Target::Repeat));
    assert_eq!(at_box(m.layout.open), Some(Target::Open));
    // Nothing on the cover, the text or the gaps of the transport row.
    for r in [m.layout.cover, m.layout.title, m.layout.album] {
        assert_eq!(at_box(r), None);
    }
    let (x, y) = at(&m, 110, 456);
    assert_eq!(m.hit(x, y), None, "between previous and play");
    assert_eq!(m.hit(m.glass.left - 5, m.glass.top + 456), None, "outside");
}

#[test]
fn a_disabled_control_has_no_hover_and_no_action() {
    let mut s = session(1, Status::Playing);
    s.controls = Controls::PAUSE | Controls::SHUFFLE;
    show(snap(s, vec![]));
    let mut m = popover(96);
    for r in [
        m.layout.previous,
        m.layout.next,
        m.layout.repeat,
        m.layout.band,
    ] {
        let (x, y) = centre(&m, r);
        assert_eq!(m.hit(x, y), None);
        assert!(!m.event(Event::MouseMove { x, y }).redraw, "no plate");
        click(&mut m, r);
    }
    assert!(acts().is_empty());
    let play = m.layout.play;
    click(&mut m, play);
    assert_eq!(acts(), [command(Command::PlayPause)], "pause is enabled");
}

#[test]
fn a_session_without_controls_does_nothing_and_a_vanished_one_too() {
    let mut s = session(1, Status::Playing);
    s.controls = Controls::NONE;
    show(snap(s, vec![]));
    let mut m = popover(96);
    for r in [
        m.layout.play,
        m.layout.previous,
        m.layout.next,
        m.layout.band,
    ] {
        click(&mut m, r);
    }
    assert!(acts().is_empty());
    // The session left and its last content stays for the grace: nothing is sent to it.
    let mut gone = snap(session(1, Status::Playing), vec![]);
    gone.view.live = false;
    show(gone);
    let mut m = popover(96);
    for r in [m.layout.play, m.layout.next] {
        click(&mut m, r);
    }
    assert!(acts().is_empty());
    assert!(m.enabled(Target::Open), "the app can still be opened");
}

#[test]
fn the_plate_follows_the_pointer_and_the_press() {
    let mut m = playing_alone();
    let (x, y) = centre(&m, m.layout.next);
    assert!(m.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(m.hover, Some(Target::Next));
    assert!(
        !m.event(Event::MouseMove { x: x + 1, y }).redraw,
        "same target"
    );
    assert!(press(&mut m, x, y).redraw);
    assert_eq!(m.pressed, Some(Target::Next));
    // Released elsewhere: no action.
    let (ox, oy) = centre(&m, m.layout.previous);
    release(&mut m, ox, oy);
    assert!(acts().is_empty() && m.pressed.is_none());
    // A secondary button does nothing.
    m.event(Event::MouseDown {
        x,
        y,
        primary: false,
    });
    m.event(Event::MouseUp {
        x,
        y,
        primary: false,
    });
    assert!(acts().is_empty());
    m.event(Event::MouseMove {
        x: m.glass.left - 20,
        y,
    });
    assert_eq!(m.hover, None);
}

#[test]
fn a_press_on_the_band_jumps_the_knob_a_drag_follows_and_the_release_seeks() {
    let mut m = opened(96);
    let (t, left) = (m.layout.track, m.glass.left);
    let x_at = |part: i32| left + t.x + t.w * part / 100;
    let y = m.glass.top + t.y;
    assert!(press(&mut m, x_at(25), y).redraw);
    assert_eq!(m.drag, Some(0.25));
    assert!(acts().is_empty(), "nothing is sent while the knob is held");
    assert_eq!(
        m.shown_ticks().map(|(_, p)| p),
        Some(50 * SEC),
        "the knob shows the position"
    );
    // The drag goes on outside the glass: below and left of it, to the very start.
    assert!(
        m.event(Event::MouseMove {
            x: m.glass.left - 300,
            y: y + 900
        })
        .redraw
    );
    assert_eq!(m.drag, Some(0.0));
    m.event(Event::MouseMove { x: x_at(75), y });
    assert_eq!(m.drag, Some(0.75));
    release(&mut m, x_at(75), y);
    assert_eq!(acts(), [command(Command::Seek(150 * SEC))]);
    assert_eq!(m.drag, None);
    // Until the player answers (or 2 s pass) the requested position is shown.
    assert_eq!(m.shown_ticks().map(|(_, p)| p), Some(150 * SEC));
    set_clock(1000 + 2000, BASE);
    assert_eq!(
        m.shown_ticks().map(|(_, p)| p),
        Some(60 * SEC),
        "the player's own again"
    );
}

#[test]
fn the_seek_maths_clamps_to_the_track_and_to_what_the_player_allows() {
    let mut s = session(1, Status::Paused);
    if let Some(t) = s.timeline.as_mut() {
        (t.min_seek, t.max_seek) = (10 * SEC, 190 * SEC);
    }
    show(snap(s, vec![]));
    let mut m = popover(96);
    let t = m.layout.track;
    let y = m.glass.top + t.y;
    for (x, want) in [
        (m.glass.left + t.x, 10 * SEC),
        (m.glass.left + t.x + t.w - 1, 190 * SEC),
        (m.glass.left + t.x + t.w / 2, 100 * SEC),
    ] {
        press(&mut m, x, y);
        release(&mut m, x, y);
        assert_eq!(acts(), [command(Command::Seek(want))]);
    }
}

#[test]
fn escape_during_the_drag_cancels_it_and_the_popover_stays() {
    let mut m = opened(96);
    let t = m.layout.track;
    let (x, y) = (m.glass.left + t.x + t.w / 2, m.glass.top + t.y);
    press(&mut m, x, y);
    let r = key(&mut m, VK_ESCAPE);
    assert!(r.redraw && !r.close);
    assert_eq!(m.drag, None);
    release(&mut m, x, y);
    assert!(acts().is_empty(), "no seek was sent");
    assert!(key(&mut m, VK_ESCAPE).close, "the next Esc closes");
}

#[test]
fn losing_the_capture_ends_the_drag_without_a_seek() {
    let mut m = opened(96);
    let t = m.layout.track;
    let (x, y) = (m.glass.left + t.x + 10, m.glass.top + t.y);
    press(&mut m, x, y);
    assert!(m.drag.is_some());
    assert!(m.event(Event::CaptureLost).redraw);
    assert!(m.drag.is_none() && m.pressed.is_none());
    assert!(acts().is_empty());
}

#[test]
fn a_player_without_a_seek_range_has_no_seek_bar_to_press() {
    for edit in [
        |s: &mut Session| s.controls = Controls::PLAY | Controls::PAUSE,
        |s: &mut Session| s.timeline = None,
        |s: &mut Session| {
            if let Some(t) = s.timeline.as_mut() {
                t.max_seek = t.min_seek;
            }
        },
    ] {
        let mut s = session(1, Status::Playing);
        edit(&mut s);
        show(snap(s, vec![]));
        let mut m = popover(96);
        let (x, y) = centre(&m, m.layout.band);
        assert_eq!(m.hit(x, y), None);
        press(&mut m, x, y);
        assert_eq!(m.drag, None);
        release(&mut m, x, y);
        assert!(acts().is_empty());
    }
}

#[test]
fn the_open_row_asks_to_open_the_app_and_closes() {
    let mut m = playing_alone();
    let open = m.layout.open;
    assert!(click(&mut m, open).close);
    assert_eq!(
        acts(),
        [Act::Open {
            target: AppTarget::from_aumid("App1.exe"),
            running: None
        }]
    );
}

#[test]
fn the_open_row_names_the_running_app_so_it_comes_to_the_front() {
    let running = AppId::from_path(r"c:\spotify\spotify.exe").unwrap();
    let mut s = snap(session(1, Status::Playing), vec![]);
    s.source.running = Some(running.clone());
    show(s);
    let mut m = popover(96);
    let open = m.layout.open;
    assert!(click(&mut m, open).close);
    assert!(matches!(
        acts().as_slice(),
        [Act::Open { running: Some(id), .. }] if *id == running
    ));
}
