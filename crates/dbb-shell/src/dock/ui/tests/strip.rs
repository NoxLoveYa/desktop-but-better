//! The strip under the glass is part of the dock's hover area (`View::hover_holds`, `View::cursor_moved`,
//! `View::hands_over`, `View::eats_strip_click`): the same magnification as on the glass, a hand-over without a leave, a
//! real leave downward or sideways, no enter while the dock hides, the rows of the window only without the trigger.

use super::cover::placed_view;
use super::cursor::window_of;
use super::*;
use crate::dock::autohide::{Machine, Phase};
use crate::dock::input::{self, Effect, Kind as Btn, Mouse};
use crate::dock::trigger::Event;

/// A placed auto-hiding view whose rule is `m`, with seven icon slots (so the magnification has something to aim at).
fn view_with(m: Machine) -> View {
    let mut v = placed_view(0);
    v.ah = Some(m);
    v.kinds = icons(7);
    v.slots = vec![Slot::Divider; 7];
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

/// A dock that is not an auto-hiding one: no rule, no trigger (the `reserve` and `overlay` modes).
fn reserve_view() -> View {
    let mut v = placed_view(0);
    v.settings.space = DockSpace::Reserve;
    v.kinds = icons(7);
    v.slots = vec![Slot::Divider; 7];
    v
}

/// A point on the glass and one in the strip under it, both in screen column `x`: the strip's is on the bottom row.
fn glass_and_strip(v: &View, x: i32) -> ((i32, i32), (i32, i32)) {
    let g = v.rest_glass().unwrap();
    assert!(g.bottom + 2 < v.monitor.bottom, "there is a strip");
    ((x, g.top + 10), (x, v.monitor.bottom - 1))
}

/// The aims of the icons for a hover that heard `m`, as `View::on_mouse` sets them (the cursor's x, then `retarget`).
fn aims(v: &mut View, m: Mouse) -> Vec<f32> {
    v.state.inside = true;
    v.cursor_dx = m.x - v.geom.unwrap().metrics.window_w as f32 / 2.0;
    v.retarget();
    v.target_a.clone()
}

/// What the dock hears of a trigger move at `cursor` while the hover is on.
fn heard(v: &mut View, cursor: (i32, i32)) -> Mouse {
    v.state.inside = true;
    v.cursor_moved(window_of(v), cursor).expect("a move")
}

#[test]
fn the_strip_magnifies_the_icons_exactly_as_the_glass_does_for_the_same_column() {
    let mut v = view_with(shown());
    let w = window_of(&v);
    let g = v.rest_glass().unwrap();
    for x in [g.left + 40, (g.left + g.right) / 2, g.right - 7] {
        let (glass, strip) = glass_and_strip(&v, x);
        assert!(v.hover_holds(w, strip.0, strip.1), "x = {x}");
        let (on_glass, in_strip) = (heard(&mut v, glass), heard(&mut v, strip));
        assert_eq!(on_glass.x, in_strip.x, "the same column, the same x");
        let (a, b) = (aims(&mut v, on_glass), aims(&mut v, in_strip));
        assert!(a.iter().any(|s| *s > 1.0), "something is magnified");
        assert_eq!(a, b, "x = {x}");
    }
    // The curve follows the cursor along the strip.
    let (_, left) = glass_and_strip(&v, g.left + 30);
    let (_, right) = glass_and_strip(&v, g.right - 30);
    let (l, r) = (heard(&mut v, left), heard(&mut v, right));
    assert_ne!(aims(&mut v, l), aims(&mut v, r));
}

#[test]
fn crossing_the_border_either_way_keeps_the_hover_on_and_the_springs_where_they_are() {
    let mut v = view_with(shown());
    let w = window_of(&v);
    let (glass, strip) = glass_and_strip(&v, v.rest_glass().unwrap().left + 90);
    let on_glass = heard(&mut v, glass);
    let before = aims(&mut v, on_glass);
    for (from, to) in [(glass, strip), (strip, glass)] {
        // The trigger's enter or leave at the border: the hover is on at both ends, nothing to say.
        v.state.inside = true;
        assert_eq!(v.cursor_event(w, to), None, "{from:?} to {to:?}");
        // The move that follows is a move of the hover that is on, at the cursor's column.
        let m = v.cursor_moved(w, to).expect("a move");
        assert_eq!(m.kind, Btn::Move);
        let mut effects = Vec::new();
        let under = input::hit(&v.frame, &v.kinds, m.x);
        v.state.apply(m, under, &mut effects);
        assert!(
            !effects.contains(&Effect::Enter) && !effects.contains(&Effect::Leave),
            "no enter and leave pair: {effects:?}"
        );
        assert!(v.state.inside);
        assert_eq!(aims(&mut v, m), before, "the aims are the same: no reset");
    }
}

#[test]
fn leaving_the_strip_downward_or_sideways_ends_the_hover() {
    let mut v = view_with(shown());
    let w = window_of(&v);
    let g = v.rest_glass().unwrap();
    let mid = (g.left + g.right) / 2;
    v.state.inside = true;
    // Down: the next monitor's pixel, or the row below the edge.
    let below = (mid, v.monitor.bottom);
    assert!(!v.hover_holds(w, below.0, below.1));
    // Sideways, in the strip's rows and in the margin of the band.
    let beside = [
        (g.left - 1, v.monitor.bottom - 1),
        (g.right + 5, g.bottom + 2),
    ];
    for c in [below, beside[0], beside[1]] {
        assert!(!v.hover_holds(w, c.0, c.1), "{c:?}");
        for m in [v.cursor_event(w, c), v.cursor_moved(w, c)] {
            assert_eq!(m.map(|m| m.kind), Some(Btn::Leave), "{c:?}");
        }
    }
    // Above the glass is not the dock's either, while it is not hovered.
    v.state.inside = false;
    assert_eq!(
        v.cursor_moved(w, below),
        None,
        "a hover that is off hears no move"
    );
}

#[test]
fn a_hiding_dock_gets_no_enter_from_a_cursor_resting_in_the_strip() {
    let mut v = view_with(hiding());
    let g = v.rest_glass().unwrap();
    let rest = ((g.left + g.right) / 2, v.monitor.bottom - 1);
    for step in 0..=10 {
        v.hide_f = step as f32 / 10.0;
        let w = window_of(&v);
        assert_eq!(v.cursor_event(w, rest), None, "frame {step}");
        assert_eq!(v.cursor_moved(w, rest), None, "frame {step}");
    }
    // Hovered while it was settled, then hiding: only the leave is heard, as before.
    v.state.inside = true;
    v.hide_f = 0.5;
    let away = (rest.0, v.monitor.top + 5);
    let m = v.cursor_event(window_of(&v), away).expect("a leave");
    assert_eq!(m.kind, Btn::Leave);
}

#[test]
fn a_rising_dock_takes_the_cursor_at_the_bottom_edge_once_the_glass_is_above_it() {
    let mut v = view_with({
        let mut m = Machine::new(true);
        m.over(true);
        m
    });
    let g = v.rest_glass().unwrap();
    let rest = ((g.left + g.right) / 2, v.monitor.bottom - 1);
    // Just started: the glass is below the monitor; later it clears the bottom row and the strip is the cursor's.
    v.hide_f = 0.95;
    assert_eq!(v.cursor_event(window_of(&v), rest), None);
    v.hide_f = 0.0;
    let m = v.cursor_event(window_of(&v), rest).expect("an enter");
    assert_eq!(m.kind, Btn::Move);
}

#[test]
fn without_the_trigger_the_strip_is_the_rows_of_the_window_under_the_glass() {
    let mut v = reserve_view();
    assert!(!v.trigger_feeds());
    let (w, g) = (window_of(&v), v.rest_glass().unwrap());
    let mid = (g.left + g.right) / 2;
    // The default gap (6) is inside the film (9): the window reaches the edge.
    assert!(v.hover_holds(w, mid, v.monitor.bottom - 1));
    // A gap taller than the film leaves rows of the gap that are no window of ours: not the dock's.
    v.settings.bottom_gap_px = 20;
    v.geom = Some(geometry(&v.settings, 96, &v.kinds, 2542.0));
    let (w, g) = (window_of(&v), v.rest_glass().unwrap());
    assert_eq!(w.bottom, v.monitor.bottom - 20 + 9);
    assert!(v.hover_holds(w, mid, g.bottom + 1));
    assert!(v.hover_holds(w, mid, w.bottom - 1));
    assert!(!v.hover_holds(w, mid, w.bottom));
    // The input region has the same rows (window pixels, under the glass).
    let p = crate::dock::piece(&v.geom.unwrap().metrics).rect;
    assert_eq!(
        View::strip_span((p.left, p.top, p.right, p.bottom), w.height()),
        Some((p.left, p.bottom, p.right, w.height()))
    );
    assert_eq!(View::strip_span((0, 0, 9, 40), 40), None, "no row under it");
    // The input window's own leave is heard: nothing hands over to a trigger that is not there.
    v.state.inside = true;
    assert!(!v.hands_over(w, Some((mid, g.bottom + 1)), true));
}

#[test]
fn the_band_joins_the_strip_to_the_edge_only_where_it_touches_the_window_rows() {
    let mut v = view_with(shown());
    v.settings.bottom_gap_px = 20;
    v.geom = Some(geometry(&v.settings, 96, &v.kinds, 2542.0));
    let (w, g) = (window_of(&v), v.rest_glass().unwrap());
    let mid = (g.left + g.right) / 2;
    let reach = w.bottom;
    // A band of 2 px starts at the row 1438, under the window's last row (1428): dead rows between them.
    v.settings.reveal_zone_px = 2;
    assert!(v.trigger_zone().unwrap().bounds.top > reach);
    assert!(v.hover_holds(w, mid, reach - 1));
    assert!(!v.hover_holds(w, mid, reach + 3), "a dead row");
    // A band that reaches the window's rows is one strip with them, to the edge.
    v.settings.reveal_zone_px = 14;
    assert!(v.trigger_zone().unwrap().bounds.top <= reach);
    assert!(v.hover_holds(w, mid, reach + 3));
    assert!(v.hover_holds(w, mid, v.monitor.bottom - 1));
    // A fullscreen app takes the band away: the window's rows are what is left.
    v.fullscreen = true;
    assert!(!v.hover_holds(w, mid, reach + 3));
}

#[test]
fn a_press_in_the_strip_is_not_the_docks_but_the_release_of_a_press_it_holds_is() {
    let mut v = view_with(shown());
    let g = crate::dock::piece(&v.geom.unwrap().metrics).rect;
    let (x, glass_y, strip_y) = (
        ((g.left + g.right) / 2) as f32,
        (g.top + 10) as f32,
        (g.bottom + 2) as f32,
    );
    for kind in [Btn::LeftDown, Btn::RightDown, Btn::MiddleDown, Btn::LeftUp] {
        assert!(v.eats_strip_click(Mouse::new(kind, x, strip_y)), "{kind:?}");
        assert!(
            !v.eats_strip_click(Mouse::new(kind, x, glass_y)),
            "{kind:?}"
        );
    }
    for kind in [Btn::Move, Btn::Leave] {
        assert!(
            !v.eats_strip_click(Mouse::new(kind, x, strip_y)),
            "{kind:?}"
        );
    }
    // A press the dock holds is settled by its release wherever it lands.
    let mut effects = Vec::new();
    v.kinds = icons(1);
    v.frame.cell = vec![(-1.0e4, 1.0e4)];
    v.state
        .apply(Mouse::new(Btn::LeftDown, x, glass_y), Some(0), &mut effects);
    assert!(!v.eats_strip_click(Mouse::new(Btn::LeftUp, x, strip_y)));
}

#[test]
fn the_leave_of_the_input_window_is_not_heard_when_the_cursor_went_on_to_the_trigger_in_the_strip()
{
    let mut v = view_with(shown());
    let (w, g) = (window_of(&v), v.rest_glass().unwrap());
    let strip = ((g.left + g.right) / 2, v.monitor.bottom - 1);
    v.state.inside = true;
    assert!(v.trigger_feeds());
    assert!(v.hands_over(w, Some(strip), true));
    // An icon is being dragged: the leave is heard, it cancels the drag (the trigger does not report to a dragging dock).
    v.drag = Some(Drag {
        item: 0,
        to: 0,
        dx: 0.0,
        targets: Vec::new(),
        keys: Vec::new(),
    });
    assert!(!v.hands_over(w, Some(strip), true));
    v.drag = None;
    // Something else is under the cursor (a menu over the glass): the leave is heard.
    assert!(!v.hands_over(w, Some((strip.0, g.top + 10)), false));
    assert!(!v.hands_over(w, Some(strip), false));
    // The cursor is not in the hover area, or the hover is off, or the dock is not up: the leave is heard.
    assert!(!v.hands_over(w, Some((g.left - 40, strip.1)), true));
    assert!(!v.hands_over(w, None, true));
    v.state.inside = false;
    assert!(!v.hands_over(w, Some(strip), true));
    for m in [hiding(), Machine::new(true)] {
        let mut v = view_with(m);
        v.state.inside = true;
        assert!(!v.hands_over(window_of(&v), Some(strip), true), "{m:?}");
    }
}

#[test]
fn the_trigger_posts_moves_while_the_dock_is_up_and_the_event_decodes() {
    let mut up = Machine::new(true);
    assert!(!view_with(up).trigger_feeds(), "hidden");
    up.over(true);
    assert!(view_with(up).trigger_feeds(), "rising");
    up.done();
    assert!(view_with(up).trigger_feeds(), "shown");
    assert!(!view_with(hiding()).trigger_feeds(), "going down");
    assert!(!placed_view(0).trigger_feeds(), "not in the mode");
    for e in [Event::Leave, Event::Enter, Event::Move] {
        assert_eq!(Event::from_lparam(e as isize), e);
    }
    assert_eq!(Event::from_lparam(7), Event::Leave);
}

#[test]
fn below_the_window_the_strip_is_the_columns_of_the_band_not_the_magnified_ones() {
    let mut v = view_with(shown());
    v.settings.bottom_gap_px = 12;
    v.settings.reveal_zone_px = 8;
    v.geom = Some(geometry(&v.settings, 96, &v.kinds, 2542.0));
    let w = window_of(&v);
    let band = v.trigger_zone().unwrap().bounds;
    let p = crate::dock::piece(&v.geom.unwrap().metrics).rect;
    // The icons are raised and magnified: the hover columns are wider than the band's.
    v.hover_bounds = Some((p.left - 300, p.top - 40, p.right + 300, p.bottom));
    v.state.inside = true;
    let last = v.monitor.bottom - 1;
    assert!(w.bottom < last && band.top <= w.bottom, "a joined band");
    assert!(band.right + 1 < w.left + p.right + 300 && band.left - 1 > w.left + p.left - 300);
    // The window's own rows have the magnified columns (the input window reports them).
    assert!(v.hover_holds(w, band.right + 1, w.bottom - 1));
    // Under the window only the band's columns have a reporter: elsewhere nobody would tell the dock the cursor left.
    for x in [band.right + 1, band.left - 1] {
        assert!(!v.hover_holds(w, x, last), "x = {x}");
        assert_eq!(
            v.cursor_event(w, (x, last)).map(|m| m.kind),
            Some(Btn::Leave)
        );
    }
    for x in [band.right - 1, band.left, (band.left + band.right) / 2] {
        assert!(v.hover_holds(w, x, last), "x = {x}");
    }
}

#[test]
fn the_trigger_leave_ends_the_hover_when_something_else_lies_under_the_cursor() {
    let mut v = view_with(shown());
    let foreign = v.input_hwnd as isize + 1;
    v.state.inside = true;
    // The input window is what is there (the cursor went on to the glass): the hover stays.
    assert_eq!(v.covered_leave(Some(v.input_hwnd as isize)), None);
    // A window that went topmost over the band, or nothing at all: nobody reports the cursor, the hover ends.
    for under in [Some(foreign), None] {
        let m = v.covered_leave(under).expect("a leave");
        assert_eq!(m.kind, Btn::Leave, "{under:?}");
    }
    // A hover that is off has nothing to end.
    v.state.inside = false;
    assert_eq!(v.covered_leave(Some(foreign)), None);
}

#[test]
fn an_overlay_dock_keeps_the_glass_only_in_its_input_and_its_hover() {
    let mut v = reserve_view();
    assert!(v.strip_in_input(), "reserve");
    assert!(view_with(shown()).strip_in_input(), "autohide");
    v.settings.space = DockSpace::Overlay;
    assert!(!v.strip_in_input(), "overlay");
    let (w, g) = (window_of(&v), v.rest_glass().unwrap());
    let mid = (g.left + g.right) / 2;
    assert!(v.hover_holds(w, mid, g.bottom - 1));
    assert!(
        !v.hover_holds(w, mid, g.bottom + 1),
        "under the glass is not the dock's"
    );
    assert!(!v.hover_holds(w, mid, v.monitor.bottom - 1));
}
