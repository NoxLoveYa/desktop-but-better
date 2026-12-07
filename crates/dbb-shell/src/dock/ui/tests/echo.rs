//! What the input window forwards while the dock hides (`View::is_echo`), and which button messages of the trigger the
//! dock takes (`View::route_click` with `State::holds`).

use super::cover::placed_view;
use super::cursor::window_of;
use super::*;
use crate::dock::autohide::{Machine, Phase};
use crate::dock::input::{self, Effect, Kind as Btn, Mouse};

fn view_with(m: Machine) -> View {
    let mut v = placed_view(0);
    v.ah = Some(m);
    v
}

fn shown() -> Machine {
    Machine::new(false)
}

fn hiding() -> Machine {
    let mut m = shown();
    m.over(false);
    m.timer();
    assert_eq!(m.phase(), Phase::Hiding);
    m
}

/// A small zone and a cursor at rest in the gap under the glass, where the trigger does not hold it.
fn gap_view() -> (View, (i32, i32)) {
    let mut v = view_with(shown());
    v.settings.reveal_zone_px = 2;
    let g = v.rest_glass().unwrap();
    let cursor = ((g.left + g.right) / 2, g.bottom + 1);
    assert!(v.trigger_zone().unwrap().bounds.top > cursor.1);
    (v, cursor)
}

/// The dock hides over a cursor that rested at `rested` when the hide began; every frame of the slide the input window
/// forwards a move to `at(frame)` (screen pixels), and the dock hears it unless it is an echo. How often did a frame
/// start a reveal, and where is the rule after the last one?
fn hide_forwarding(
    v: &mut View,
    rested: (i32, i32),
    at: impl Fn(usize) -> (i32, i32),
) -> (usize, Phase) {
    let mut m = hiding();
    v.hide_cursor = Some(rested);
    let mut reveals = 0;
    for frame in 0..=10 {
        v.hide_f = frame as f32 / 10.0;
        v.ah = Some(m);
        let (w, p) = (window_of(v), at(frame));
        // The forwarded point may be a frame behind the window (relative to where it was): only the cursor counts.
        let fwd = Mouse::new(Btn::Move, (p.0 - w.left) as f32, (p.1 - w.top - 7) as f32);
        if !v.is_echo(Some(p), fwd) {
            v.state.inside = true;
            reveals += usize::from(m.over(true).slide == Some(autohide::SHOWN));
        }
    }
    (reveals, m.phase())
}

#[test]
fn the_move_the_system_posts_for_a_window_sliding_under_a_still_cursor_does_not_bounce_the_hide() {
    let (mut v, cursor) = gap_view();
    assert_eq!(
        hide_forwarding(&mut v, cursor, |_| cursor),
        (0, Phase::Hiding)
    );
    assert!(!v.state.inside, "the hover never came on");
}

#[test]
fn a_move_to_another_point_while_hiding_is_the_users_and_reveals() {
    let (mut v, cursor) = gap_view();
    let moved = |_| (cursor.0 + 3, cursor.1);
    assert_eq!(
        hide_forwarding(&mut v, cursor, moved),
        (1, Phase::Revealing)
    );
    // Only a move of the hiding dock is held back: a rising or settled one hears every move.
    let (mut v, cursor) = gap_view();
    v.hide_cursor = Some(cursor);
    let w = window_of(&v);
    let fwd = Mouse::new(
        Btn::Move,
        (cursor.0 - w.left) as f32,
        (cursor.1 - w.top) as f32,
    );
    assert!(
        !v.is_echo(Some(cursor), fwd),
        "a dock that is not hiding hears it"
    );
    v.ah = Some(hiding());
    assert!(v.is_echo(Some(cursor), fwd));
    assert!(!v.is_echo(None, fwd), "an unknown cursor is never an echo");
    let press = Mouse::new(Btn::LeftDown, fwd.x, fwd.y);
    assert!(!v.is_echo(Some(cursor), press), "only a move is an echo");
}

// --- the clicks the trigger hands on --------------------------------------------------------------------------

/// A view whose dock has one icon, as wide as the window: every x is on it.
fn one_icon_view() -> View {
    let mut v = view_with(shown());
    v.kinds = icons(1);
    v.frame.cell = vec![(-1.0e4, 1.0e4)];
    v
}

/// The trigger's message `msg` at screen point `at`, as the trigger window posts it (`lParam` in its pixels), taken
/// through `input::decode`, `View::route_click` and the state's rules (`View::on_mouse` without the window).
fn deliver(v: &mut View, msg: u32, at: (i32, i32)) -> Vec<Effect> {
    let (w, band) = (window_of(v), v.trigger_zone().unwrap().bounds);
    let (x, y) = ((at.0 - band.left) as isize, (at.1 - band.top) as isize);
    let m = input::decode(msg, (y << 16) | (x & 0xFFFF)).expect("a mouse message");
    let mut out = Vec::new();
    if let Some(routed) = v.route_click(w, band, m) {
        let under = input::hit(&v.frame, &v.kinds, routed.x);
        v.state.apply(routed, under, &mut out);
    }
    out
}

/// On the glass, inside the band, and in the gap under the glass (the band's, not the dock's).
fn points(v: &View) -> ((i32, i32), (i32, i32)) {
    let (g, band) = (v.rest_glass().unwrap(), v.trigger_zone().unwrap().bounds);
    let mid = (g.left + g.right) / 2;
    assert!(g.bottom + 1 < band.bottom);
    ((mid, band.top.max(g.top)), (mid, g.bottom + 1))
}

#[test]
fn a_click_through_the_band_is_one_press_and_one_click() {
    let mut v = one_icon_view();
    let (glass, _) = points(&v);
    let down = deliver(&mut v, input::WM_LBUTTONDOWN, glass);
    let up = deliver(&mut v, input::WM_LBUTTONUP, glass);
    let all: Vec<Effect> = down.into_iter().chain(up).collect();
    let count = |f: fn(&Effect) -> bool| all.iter().filter(|e| f(e)).count();
    assert_eq!(count(|e| matches!(e, Effect::Press { down: true, .. })), 1);
    assert_eq!(count(|e| matches!(e, Effect::Press { down: false, .. })), 1);
    assert_eq!(count(|e| matches!(e, Effect::Click { .. })), 1);
    assert!(!v.state.holds(Btn::LeftUp), "settled");
}

#[test]
fn a_press_the_dock_took_is_settled_by_its_release_in_the_gap() {
    let mut v = one_icon_view();
    let (glass, gap) = points(&v);
    deliver(&mut v, input::WM_LBUTTONDOWN, glass);
    assert!(v.state.holds(Btn::LeftUp), "the dock holds the press");
    let up = deliver(&mut v, input::WM_LBUTTONUP, gap);
    assert!(up.contains(&Effect::Press {
        item: 0,
        down: false
    }));
    assert!(!v.state.holds(Btn::LeftUp), "no stuck press");
}

#[test]
fn a_release_without_a_press_the_dock_took_is_the_bands() {
    let mut v = one_icon_view();
    let (glass, gap) = points(&v);
    for (up, down, kind) in [
        (input::WM_LBUTTONUP, input::WM_LBUTTONDOWN, Btn::LeftUp),
        (input::WM_MBUTTONUP, input::WM_MBUTTONDOWN, Btn::MiddleUp),
        (input::WM_RBUTTONUP, input::WM_RBUTTONDOWN, Btn::RightUp),
    ] {
        // The press was the band's (in the gap); its release over the glass is not the dock's, a right one opens no menu.
        deliver(&mut v, down, gap);
        assert!(deliver(&mut v, up, glass).is_empty(), "{kind:?}");
        // With the press forwarded, the release is.
        deliver(&mut v, down, glass);
        assert!(v.state.holds(kind), "{kind:?}");
        assert!(!deliver(&mut v, up, gap).is_empty(), "{kind:?}");
        assert!(!v.state.holds(kind));
    }
    let right = deliver(&mut v, input::WM_RBUTTONDOWN, glass);
    assert!(!right.contains(&Effect::Context(Some(0))));
    assert!(deliver(&mut v, input::WM_RBUTTONUP, glass).contains(&Effect::Context(Some(0))));
}
