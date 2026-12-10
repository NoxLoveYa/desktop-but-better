use super::super::link;
use super::super::testutil::{Fixture, Spec, DPI, DPI_B, WORK, WORK_B};
use crate::popup::{CloseReason, Content, Event};

/// A cursor on the first monitor, and on the second.
const ON_A: (i32, i32) = (100, 100);
const ON_B: (i32, i32) = (3000, 100);

fn ms(n: i64) -> i64 {
    n * 10_000
}

fn animated() -> Fixture {
    let mut f = Fixture::new(Spec {
        animate: true,
        ..Spec::default()
    });
    // The open run is over.
    f.panel.on_event(Event::Frame { now: i64::MAX });
    assert!(!f.panel.animating());
    f
}

fn typed(f: &mut Fixture, text: &str) {
    for c in text.chars() {
        f.panel.on_event(Event::Char(c));
    }
}

/// What the session shows of the user's work: the query, the caret, the selection.
fn state(f: &Fixture) -> (String, usize, usize, Option<dbb_launcher::view::Focus>) {
    let v = f.panel.session.view();
    (v.query.clone(), v.caret, v.anchor, v.focus)
}

#[test]
fn with_animations_off_the_panel_moves_at_once_and_keeps_what_was_typed() {
    let mut f = Fixture::new(Spec::default());
    typed(&mut f, "note");
    f.panel.on_event(Event::Key(0x28));
    let (before, plan_a) = (state(&f), f.panel.plan()[0]);
    let r = f.panel.follow(ON_B);
    assert!(r.redraw && !r.close);
    assert_eq!((f.panel.work, f.panel.dpi), (WORK_B, DPI_B));
    assert_eq!(
        state(&f),
        before,
        "the same session: query, caret, selection"
    );
    let plan_b = f.panel.plan()[0];
    assert_ne!(plan_b, plan_a);
    assert!(
        plan_b.glass.left >= WORK_B.left && plan_b.glass.right <= WORK_B.right,
        "the window is on the second monitor: {:?}",
        plan_b.glass
    );
    assert!(f.panel.dest.is_none() && !f.panel.animating());
    // The layout is the second monitor's: the glass is the scaled size, not the first monitor's.
    assert!(f.panel.geo.max_glass().width() > plan_a.glass.width());
    // And back.
    f.panel.follow(ON_A);
    assert_eq!((f.panel.work, f.panel.dpi), (WORK, DPI));
    assert_eq!(f.panel.plan()[0], plan_a);
}

#[test]
fn an_animated_panel_plays_the_close_run_then_the_open_run_on_the_other_monitor() {
    let mut f = animated();
    typed(&mut f, "no");
    let before = state(&f);
    let r = f.panel.follow(ON_B);
    assert!(r.redraw);
    assert!(f.panel.animating(), "the host holds its frame clock");
    assert_eq!(f.panel.work, WORK, "still on the first monitor");
    // The mouse is not heard on the way, the keyboard is.
    let click = f.panel.on_event(Event::MouseDown {
        x: 100,
        y: 100,
        primary: true,
    });
    assert!(!click.close && !click.redraw);
    typed(&mut f, "t");
    assert_eq!(state(&f).0, "not", "nothing typed on the way is lost");
    // 90 ms: one frame short, then the last tick of the run moves the window.
    f.panel.on_event(Event::Frame { now: ms(1_000) });
    let r = f.panel.on_event(Event::Frame { now: ms(1_089) });
    assert_eq!(f.panel.work, WORK, "89 ms: still leaving");
    assert!(r.redraw);
    let r = f.panel.on_event(Event::Frame { now: ms(1_090) });
    assert!(
        r.redraw,
        "the move's frame draws the window on its new place"
    );
    assert_eq!((f.panel.work, f.panel.dpi), (WORK_B, DPI_B));
    assert_eq!(state(&f).0, "not");
    assert_eq!(state(&f).1, before.1 + 1, "the caret moved with the text");
    // The open run plays there and ends with the clock given back.
    assert!(f.panel.animating());
    assert_eq!(f.panel.motion.pose().fade, 0.0, "it comes in from nothing");
    f.panel.on_event(Event::Frame { now: ms(1_100) });
    assert!(f.panel.animating());
    f.panel.on_event(Event::Frame { now: ms(1_240) });
    assert!(!f.panel.animating());
    // The mouse is heard again.
    let hover = f.panel.on_event(Event::MouseMove { x: 3000, y: 300 });
    assert!(!hover.close);
}

#[test]
fn a_cursor_on_the_panels_own_monitor_changes_nothing() {
    let mut f = animated();
    let plan = f.panel.plan()[0];
    let r = f.panel.follow(ON_A);
    assert!(!r.redraw && !r.close);
    assert!(f.panel.dest.is_none() && !f.panel.animating());
    assert_eq!(f.panel.plan()[0], plan);
}

#[test]
fn a_cursor_that_comes_back_during_the_move_leaves_the_panel_where_it_was() {
    let mut f = animated();
    f.panel.follow(ON_B);
    f.panel.follow(ON_A);
    assert!(f.panel.dest.is_none());
    let plan = f.panel.plan()[0];
    f.panel.on_event(Event::Frame { now: ms(2_000) });
    f.panel.on_event(Event::Frame { now: ms(2_090) });
    assert_eq!((f.panel.work, f.panel.dpi), (WORK, DPI));
    assert_eq!(f.panel.plan()[0], plan);
    assert!(f.panel.animating(), "it still comes back in");
    f.panel.on_event(Event::Frame { now: ms(2_100) });
    f.panel.on_event(Event::Frame { now: ms(2_240) });
    assert!(!f.panel.animating());
}

#[test]
fn a_cursor_that_moves_on_while_the_panel_leaves_sends_it_to_the_last_monitor() {
    let mut f = animated();
    f.panel.follow(ON_B);
    // A third place on the second monitor: the same destination.
    let r = f.panel.follow((4000, 800));
    assert!(!r.close);
    f.panel.on_event(Event::Frame { now: ms(3_000) });
    f.panel.on_event(Event::Frame { now: ms(3_090) });
    assert_eq!(f.panel.work, WORK_B);
}

#[test]
fn the_one_dpi_change_a_move_brings_is_the_moves_own_and_nothing_else_is() {
    let mut f = Fixture::new(Spec::default());
    assert!(
        !f.panel.expects_system_change(Some(DPI_B)),
        "a panel that never moved: a DPI change closes it"
    );
    f.panel.follow(ON_B);
    // Another change (a display change, a work area) is not the move's, nor is a DPI the move does not lead to.
    assert!(!f.panel.expects_system_change(None));
    assert!(!f.panel.expects_system_change(Some(DPI)));
    // The change to the scale of the monitor it moved to is, once.
    assert!(f.panel.expects_system_change(Some(DPI_B)));
    assert!(
        !f.panel.expects_system_change(Some(DPI_B)),
        "used up: a later change closes the panel"
    );
}

#[test]
fn a_dpi_change_that_never_came_is_forgotten_at_the_next_move_and_when_the_panel_closes() {
    let mut f = animated();
    // An earlier move expected a change that never came; a new move starts afresh (while it plays the close run, no
    // change is expected yet).
    f.panel.expected_dpi = Some(DPI);
    f.panel.follow(ON_B);
    assert!(f.panel.animating() && f.panel.work == WORK, "still leaving");
    assert_eq!(f.panel.expected_dpi, None);
    assert!(!f.panel.expects_system_change(Some(DPI)));
    // Closing drops it too.
    f.panel.expected_dpi = Some(DPI_B);
    f.panel.closed(CloseReason::Dismissed);
    assert_eq!(f.panel.expected_dpi, None);
}

#[test]
fn a_move_between_monitors_of_one_scale_expects_no_dpi_change() {
    let mut f = Fixture::new(Spec::default());
    // The second monitor with the first one's scale: the window does not change scale, so no change is waited for.
    f.panel.dest = Some((WORK_B, DPI));
    f.panel.settle_move();
    assert_eq!(f.panel.work, WORK_B);
    assert_eq!(f.panel.expected_dpi, None);
    assert!(!f.panel.expects_system_change(Some(DPI)));
}

#[test]
fn the_monitor_not_its_work_area_decides_whether_the_panel_moves() {
    let mut f = Fixture::new(Spec::default());
    // A bar took a strip of the panel's own monitor: the work area differs from the one the panel was made with.
    f.panel.work = dbb_launcher::layout::RectI::new(0, 40, 1920, 1080);
    let plan = f.panel.plan()[0];
    let r = f.panel.follow(ON_A);
    assert!(!r.redraw, "the cursor is on the panel's monitor: it stays");
    assert!(f.panel.dest.is_none());
    assert_eq!(f.panel.plan()[0], plan);
}

#[test]
fn the_app_is_told_where_the_panel_went() {
    let mut f = Fixture::new(Spec::default());
    crate::launcher::summon::take_moved();
    f.panel.follow(ON_A);
    assert_eq!(
        crate::launcher::summon::take_moved(),
        None,
        "it did not move"
    );
    f.panel.follow(ON_B);
    let (x, y) = crate::launcher::summon::take_moved().expect("it moved");
    assert!(
        (WORK_B.left..WORK_B.right).contains(&x) && (WORK_B.top..WORK_B.bottom).contains(&y),
        "a point on the second monitor: {x}, {y}"
    );
}

#[test]
fn the_panel_leaves_the_mouse_to_the_bars() {
    let f = Fixture::new(Spec::default());
    assert!(
        !f.panel.holds_mouse(),
        "no capture at rest: the bars hear the cursor"
    );
}

#[test]
fn a_panel_that_is_closing_does_not_follow() {
    let mut f = animated();
    f.panel.on_event(Event::Key(0x1B));
    assert!(f.panel.animating(), "the close run");
    let r = f.panel.follow(ON_B);
    assert!(!r.redraw);
    assert_eq!(f.panel.work, WORK);
}

#[test]
fn the_app_tells_the_panel_through_the_link() {
    let mut f = Fixture::new(Spec::default());
    link::request_follow(ON_B);
    let r = f.panel.external_changed();
    assert!(r.redraw);
    assert_eq!(f.panel.work, WORK_B);
    assert_eq!(link::take_follow(), None, "taken once");
}
