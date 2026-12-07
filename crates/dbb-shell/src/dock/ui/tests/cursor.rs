//! The hover of an auto-hiding dock follows its window while it slides (`View::cursor_event`, `View::route_click`, what
//! `View::sync_cursor` reads from the system and applies).

use super::cover::placed_view;
use super::*;
use crate::dock::autohide::{Machine, Phase};
use crate::dock::input::{Kind as Btn, Mouse};
use crate::dock::{piece, placement, window_rect};

/// The dock's window (screen pixels) where its slide has it.
pub(super) fn window_of(v: &View) -> Rect {
    placement::slid(
        window_rect(v.strip.unwrap(), &v.geom.unwrap().metrics),
        v.monitor.bottom,
        v.offset(),
    )
}

fn view_with(m: Machine) -> View {
    let mut v = placed_view(0);
    v.ah = Some(m);
    v
}

/// Shown and covered: the dock hides when nothing holds it.
fn shown() -> Machine {
    Machine::new(false)
}

/// On its way up (the cursor is on the trigger).
fn revealing() -> Machine {
    let mut m = Machine::new(true);
    m.over(true);
    assert_eq!(m.phase(), Phase::Revealing);
    m
}

/// On its way down (the cursor left, the leave time ran out).
fn hiding() -> Machine {
    let mut m = shown();
    m.over(false);
    m.timer();
    assert_eq!(m.phase(), Phase::Hiding);
    m
}

/// A point `dy` rows below the top of the glass of the window where it is now, on its middle column (screen pixels).
fn on_slid_glass(v: &View, dy: i32) -> (i32, i32) {
    let (w, p) = (window_of(v), piece(&v.geom.unwrap().metrics).rect);
    (w.left + (p.left + p.right) / 2, w.top + p.top + dy)
}

#[test]
fn a_revealing_dock_hears_the_cursor_enter_where_the_rising_glass_reaches_it() {
    let mut v = view_with(revealing());
    v.hide_f = 0.2;
    let (w, c) = (window_of(&v), on_slid_glass(&v, 5));
    assert!(c.1 < v.monitor.bottom, "the glass is still on the monitor");
    let m = v.cursor_event(w, c).expect("an enter");
    assert_eq!(m.kind, Btn::Move);
    assert_eq!((m.x, m.y), ((c.0 - w.left) as f32, (c.1 - w.top) as f32));
    v.state.inside = true;
    assert_eq!(v.cursor_event(w, c), None, "already in: nothing to say");
    // The settle frame of the slide: still an enter (the dock is shown now).
    let mut v = view_with(shown());
    assert!(
        matches!(v.cursor_event(window_of(&v), on_slid_glass(&v, 5)), Some(m) if m.kind == Btn::Move)
    );
    v.state.inside = true;
    assert_eq!(v.cursor_event(window_of(&v), on_slid_glass(&v, 5)), None);
}

#[test]
fn a_hiding_dock_gets_no_enter_from_the_glass_sliding_over_the_cursor_but_still_hears_a_leave() {
    let mut v = view_with(hiding());
    v.hide_f = 0.2;
    let (w, c) = (window_of(&v), on_slid_glass(&v, 5));
    assert!(v.input_holds(w, c.0, c.1), "the glass is under the cursor");
    assert_eq!(
        v.cursor_event(w, c),
        None,
        "a hide is not turned into a reveal"
    );
    // The hover that was on goes off when the cursor is not on the dock any more.
    v.state.inside = true;
    let away = (c.0, v.monitor.top + 5);
    let m = v.cursor_event(w, away).expect("a leave");
    assert_eq!(m.kind, Btn::Leave);
}

#[test]
fn a_cursor_below_the_monitor_or_on_another_monitor_is_not_on_the_dock() {
    let mut v = view_with(shown());
    v.hide_f = 1.0;
    let (w, p) = (window_of(&v), piece(&v.geom.unwrap().metrics).rect);
    // The window is just below the monitor: its glass lies where the monitor under this one is.
    let below = (w.left + (p.left + p.right) / 2, w.top + p.top + 5);
    assert!(below.1 > v.monitor.bottom);
    assert!(!v.input_holds(w, below.0, below.1));
    assert_eq!(v.cursor_event(w, below), None);
    // The control: without the monitor's edge that point is on the glass.
    let mut tall = view_with(shown());
    tall.monitor.bottom += 400;
    assert!(tall.input_holds(w, below.0, below.1));
    // Beside the monitor.
    v.hide_f = 0.0;
    let w = window_of(&v);
    let (mid, top) = ((p.left + p.right) / 2 + w.left, w.top + p.top + 5);
    assert!(v.input_holds(w, mid, top));
    v.monitor.left += 2000;
    v.monitor.right += 2000;
    assert!(!v.input_holds(w, mid, top), "another monitor's pixel");
    v.state.inside = true;
    assert_eq!(
        v.cursor_event(w, (mid, top)).map(|m| m.kind),
        Some(Btn::Leave)
    );
}

/// A still cursor at `cursor` while the dock hides: every frame of the slide is read as `View::sync_cursor` reads it and
/// applied as the dock would (the hover on, the rule told). How often did a frame start a reveal, and where does the rule
/// end?
fn hide_over(v: &mut View, cursor: (i32, i32)) -> (usize, Phase) {
    let mut m = shown();
    m.over(false);
    assert_eq!(m.timer().slide, Some(autohide::HIDDEN));
    let mut reveals = 0;
    for cycle in 0..3 {
        let down = m.phase() == Phase::Hiding;
        for step in 0..=10 {
            let f = step as f32 / 10.0;
            v.hide_f = if down { f } else { 1.0 - f };
            v.ah = Some(m);
            if let Some(ev) = v.cursor_event(window_of(v), cursor) {
                v.state.inside = ev.kind == Btn::Move;
                let out = m.over(v.state.inside);
                reveals += usize::from(out.slide == Some(autohide::SHOWN));
            }
        }
        m.done();
        if m.phase() == Phase::Hidden || cycle == 2 {
            break;
        }
        // Up: the cursor is not on the dock or the trigger any more, so the leave time runs out again.
        m.over(v.state.inside);
        m.timer();
    }
    (reveals, m.phase())
}

#[test]
fn a_dock_hiding_over_a_cursor_on_the_monitor_below_does_not_bounce() {
    let mut v = view_with(shown());
    let cursor = (v.rest_glass().unwrap().left + 60, v.monitor.bottom + 20);
    // The slide does put the glass under that point (the monitor's edge is the only thing between them).
    let mut tall = view_with(shown());
    tall.monitor.bottom += 400;
    assert!((0..=10).any(|s| {
        tall.hide_f = s as f32 / 10.0;
        tall.input_holds(window_of(&tall), cursor.0, cursor.1)
    }));
    assert_eq!(hide_over(&mut v, cursor), (0, Phase::Hidden));
}

#[test]
fn a_dock_hiding_over_a_cursor_in_the_gap_under_a_small_zone_does_not_bounce() {
    let mut v = view_with(shown());
    v.settings.reveal_zone_px = 2;
    let g = v.rest_glass().unwrap();
    let cursor = ((g.left + g.right) / 2, g.bottom + 1);
    assert!(
        cursor.1 < v.monitor.bottom,
        "there is a gap under the glass"
    );
    assert!(
        v.trigger_zone().unwrap().bounds.top > cursor.1,
        "the zone is smaller than the gap: the trigger does not hold the cursor"
    );
    let mut probe = view_with(shown());
    assert!((0..=10).any(|s| {
        probe.hide_f = s as f32 / 10.0;
        probe.input_holds(window_of(&probe), cursor.0, cursor.1)
    }));
    assert_eq!(hide_over(&mut v, cursor), (0, Phase::Hidden));
}

#[test]
fn the_leave_is_tracked_once_the_dock_settles_with_the_hover_on() {
    let mut v = view_with(revealing());
    v.state.inside = true;
    assert!(
        !v.needs_leave_tracking(),
        "still rising: the enter is faked, the window is not under the cursor yet"
    );
    v.ah.as_mut().unwrap().done();
    assert!(v.needs_leave_tracking(), "settled with the cursor on it");
    v.state.inside = false;
    assert!(!v.needs_leave_tracking());
    let mut v = view_with(hiding());
    v.state.inside = true;
    assert!(!v.needs_leave_tracking());
    assert!(!placed_view(0).needs_leave_tracking(), "not in the mode");
}

// --- the clicks the trigger hands on ---------------------------------------------------------------------------

fn press(x: f32, y: f32) -> Mouse {
    Mouse {
        shift: true,
        ..Mouse::new(Btn::LeftDown, x, y)
    }
}

#[test]
fn a_click_on_the_dock_through_the_band_is_the_docks_and_one_in_the_gap_is_eaten() {
    let v = view_with(shown());
    let (w, band) = (window_of(&v), v.trigger_zone().unwrap().bounds);
    let g = v.rest_glass().unwrap();
    let mid = (g.left + g.right) / 2;
    // The glass row inside the band: the trigger's pixel (mid - band.left, row - band.top).
    let row = band.top.max(g.top);
    let m = v
        .route_click(
            w,
            band,
            press((mid - band.left) as f32, (row - band.top) as f32),
        )
        .expect("on the glass");
    assert_eq!((m.kind, m.shift), (Btn::LeftDown, true), "the keys go on");
    assert_eq!((m.x, m.y), ((mid - w.left) as f32, (row - w.top) as f32));
    // The gap under the glass is the band's: nothing for the dock.
    let gap = g.bottom + 1;
    assert!(gap < band.bottom);
    let eaten = v.route_click(
        w,
        band,
        press((mid - band.left) as f32, (gap - band.top) as f32),
    );
    assert_eq!(eaten, None);
}

#[test]
fn a_click_on_a_magnified_icon_in_the_margin_reaches_the_dock_while_it_is_hovered() {
    let mut v = view_with(revealing());
    v.hide_f = 0.3;
    let band = v.trigger_zone().unwrap().bounds;
    let p = piece(&v.geom.unwrap().metrics).rect;
    let g = v.rest_glass().unwrap();
    // The margin beside the glass at rest, on the band's top row: not the dock's while it is not hovered.
    let (x, y) = (g.left - 4, band.top);
    let at = |v: &View| {
        v.route_click(
            window_of(v),
            band,
            press((x - band.left) as f32, (y - band.top) as f32),
        )
    };
    assert_eq!(at(&v), None);
    // Hovered: the raised and grown icons are in the input region, and the click is theirs.
    let b = (
        p.left - 40,
        p.top - 40,
        p.right + 40,
        window_of(&v).height(),
    );
    v.hover_bounds = Some(b);
    // While it rises the icons are as grown as the frame on the screen says, not as the hover aims: still not theirs.
    assert_eq!(at(&v), None);
    v.frame.glass = dbb_glass::RectF {
        x: b.0 as f32,
        y: b.1 as f32,
        w: (b.2 - b.0) as f32,
        h: (b.3 - b.1) as f32,
    };
    v.hide_f = 0.0;
    let w = window_of(&v);
    let m = at(&v).expect("a grown icon");
    assert_eq!((m.x, m.y), ((x - w.left) as f32, (y - w.top) as f32));
}

#[test]
fn a_click_on_the_trigger_of_a_hidden_dock_is_not_the_docks() {
    let v = view_with(Machine::new(true));
    let (w, band) = (window_of(&v), v.trigger_zone().unwrap().bounds);
    assert_eq!(v.route_click(w, band, press(10.0, 0.0)), None);
}
