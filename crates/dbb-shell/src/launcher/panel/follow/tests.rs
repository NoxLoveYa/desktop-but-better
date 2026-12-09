use super::super::link;
use super::super::testutil::{Fixture, Spec, DPI, DPI_B, WORK, WORK_B};
use crate::popup::{Content, Event};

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
fn a_dpi_change_right_after_a_move_is_the_moves_own_and_a_later_one_is_not() {
    let mut f = Fixture::new(Spec::default());
    assert!(
        !f.panel.expects_system_change(),
        "a panel that never moved: a DPI change closes it"
    );
    f.at(1_000);
    f.panel.follow(ON_B);
    f.at(1_499);
    assert!(f.panel.expects_system_change());
    f.at(1_500);
    assert!(!f.panel.expects_system_change());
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
