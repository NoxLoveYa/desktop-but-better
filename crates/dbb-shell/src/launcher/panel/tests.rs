//! What the content decides, through the `popup::Content` the host sees.

use std::cell::Cell;
use std::rc::Rc;

use dbb_launcher::intent::Intent;
use dbb_win::backdrop::Rect;

use super::link::{self, Data, Work};
use super::testutil::{calls, ports, Fixture, NoIcons, Spec};
use super::{open_now, sync_with, Env};
use crate::launcher::testutil::{enabled, Harness};
use crate::popup::{CloseReason, Content, Event};

thread_local! {
    static TOLD: Cell<usize> = const { Cell::new(0) };
}

/// How the popup is told in a test: counted.
fn told() {
    TOLD.set(TOLD.get() + 1);
}

/// What `open` does to the link, and a panel for it.
fn opened(h: &Harness) -> Fixture {
    link::baseline(Data::of(&h.launcher));
    link::set_open(true);
    Fixture::new(Spec::default())
}

#[test]
fn the_window_plan_is_the_same_for_every_query_of_one_open() {
    let mut f = Fixture::new(Spec {
        pins: vec![super::testutil::tile("a")],
        ..Spec::default()
    });
    let first = f.panel.plan();
    assert_eq!(
        first.len(),
        1,
        "one window: the menus are drawn inside the glass"
    );
    assert_eq!(f.panel.max_levels(), 1);
    for query in ["n", "no", "note", "notepadxyz", ""] {
        for c in query.chars() {
            f.panel.on_event(Event::Char(c));
        }
        assert_eq!(f.panel.plan(), first, "after typing {query:?}");
    }
    f.panel.on_event(Event::Key(0x1B));
    assert_eq!(f.panel.plan(), first, "after Esc");
    f.panel.on_event(Event::Key(0x28));
    f.panel.on_event(Event::Key(0x5D));
    assert!(f.panel.session.view().menu.is_some());
    assert_eq!(f.panel.plan(), first, "with a menu level open");
}

#[test]
fn closing_a_panel_and_a_menu_keeps_the_host_defaults_the_launcher_needs() {
    let f = Fixture::new(Spec::default());
    assert!(
        f.panel.announces_close(),
        "a menu hold the dock took for the Start item ends with the panel"
    );
    assert!(f.panel.refracts(), "the glass follows `glass.mode`");
    assert!(f.panel.wants_text(), "the field has the keyboard");
    assert!(!f.panel.glass_hidden() && !f.panel.hands_over());
}

#[test]
fn the_panel_tells_the_hook_and_the_launcher_when_it_is_gone() {
    let mut f = Fixture::new(Spec::default());
    link::set_open(true);
    f.panel.on_event(Event::Char('n'));
    f.panel.closed(CloseReason::Dismissed);
    assert_eq!(calls(|c| c.panel_open.clone()), vec![false]);
    assert!(!link::is_open());
    assert_eq!(
        link::take_work(),
        vec![Work::Closed],
        "`Launcher::panel_closed` runs on the app's turn"
    );
}

#[test]
fn the_type_ahead_is_flushed_once_with_the_number_of_this_open() {
    let mut f = Fixture::new(Spec {
        seq: Some(41),
        ..Spec::default()
    });
    f.panel.foreground_result(true);
    assert_eq!(calls(|c| c.flush.clone()), vec![(41, true)]);
    // Taken or not, the keys held back go somewhere; only a taken foreground says they go to the panel.
    let mut g = Fixture::new(Spec {
        seq: Some(42),
        ..Spec::default()
    });
    g.panel.foreground_result(false);
    assert_eq!(calls(|c| c.flush.clone()), vec![(41, true), (42, false)]);
}

#[test]
fn an_open_the_hook_did_not_make_flushes_nothing() {
    let mut f = Fixture::new(Spec {
        seq: None,
        ..Spec::default()
    });
    f.panel.foreground_result(true);
    assert!(calls(|c| c.flush.is_empty()));
}

#[test]
fn the_open_motion_runs_on_the_host_clock_and_ends_with_a_last_frame() {
    let mut f = Fixture::new(Spec {
        animate: true,
        ..Spec::default()
    });
    assert!(
        f.panel.animating(),
        "the host holds its frame clock from the open"
    );
    let ms = |n: i64| n * 10_000;
    f.panel.on_event(Event::Frame { now: ms(5_000) });
    assert!(f.panel.animating());
    f.panel.on_event(Event::Frame { now: ms(5_139) });
    assert!(f.panel.animating(), "139 ms: one frame still to come");
    let r = f.panel.on_event(Event::Frame { now: ms(5_140) });
    assert!(r.redraw, "the last tick draws");
    assert!(!f.panel.animating(), "and the clock is given back");
}

#[test]
fn without_a_motion_the_panel_never_asks_for_the_clock() {
    let f = Fixture::new(Spec::default());
    assert!(!f.panel.animating());
}

#[test]
fn icons_that_arrive_draw_the_panel_again() {
    let mut f = Fixture::new(Spec::default());
    assert!(f.panel.time_changed().redraw);
}

#[test]
fn the_caret_rectangle_is_in_screen_pixels_inside_the_field() {
    let mut f = Fixture::new(Spec::default());
    let caret = f.panel.caret().expect("a text popup has a caret");
    let field = f.panel.geo.field();
    assert!(caret.left >= field.left && caret.right <= field.right);
    assert!(caret.top >= field.top && caret.bottom <= field.bottom);
    let _ = f.panel.plan();
}

#[test]
fn a_paste_that_arrives_is_passed_on_by_the_sync_and_typed() {
    let mut h = Harness::new(&enabled());
    let mut f = opened(&h);
    sync_with(&mut h.launcher, told);
    assert_eq!(TOLD.get(), 0, "nothing changed: the popup is not woken");
    // The worker of Ctrl+V leaves its text and wakes the app: the sync must reach the popup, with no data change.
    link::paste_slot().finish(Some("hello".to_owned()));
    sync_with(&mut h.launcher, told);
    assert_eq!(TOLD.get(), 1);
    f.panel.external_changed();
    assert_eq!(f.panel.session.view().query, "hello");
    sync_with(&mut h.launcher, told);
    assert_eq!(TOLD.get(), 1, "taken once: no second wake");
}

#[test]
fn a_paste_that_arrives_after_the_close_is_not_typed_at_the_next_open() {
    let mut h = Harness::new(&enabled());
    let mut first = opened(&h);
    let worker = link::paste_slot();
    first.panel.closed(CloseReason::Dismissed);
    worker.finish(Some("late".to_owned()));
    sync_with(&mut h.launcher, told);
    assert_eq!(TOLD.get(), 0, "no panel is open: nobody is woken");
    let mut second = opened(&h);
    sync_with(&mut h.launcher, told);
    assert_eq!(TOLD.get(), 0, "the new open has no paste");
    second.panel.external_changed();
    assert_eq!(second.panel.session.view().query, "");
}

/// The system as an open sees it in a test: a monitor, fake ports and icons, and a popup that is `show`.
fn fake_env(show: &mut dyn FnMut(Box<dyn Content>) -> Result<(), String>) -> Env<'_> {
    Env {
        work_area_at: |_, _| Some((SCREEN, 96)),
        ports: || ports(&Rc::new(Cell::new(0)), None),
        icons: || Box::new(NoIcons),
        show,
    }
}

const SCREEN: Rect = Rect {
    left: 0,
    top: 0,
    right: 1920,
    bottom: 1080,
};

#[test]
fn what_the_closed_panel_left_runs_before_a_reopen_so_the_new_open_stays_open() {
    let mut h = Harness::new(&enabled());
    h.launcher.panel_opened();
    let mut first = opened(&h);
    first.panel.closed(CloseReason::Dismissed);
    assert!(
        h.launcher.open,
        "the `Closed` of the first open waits for the app's turn"
    );
    // The real `open_now`: it runs what is left before `panel_opened` and the new window.
    let mut shown = 0;
    let mut show = |_: Box<dyn Content>| {
        shown += 1;
        Ok(())
    };
    open_now(
        &mut h.launcher,
        &enabled(),
        Some(SCREEN),
        None,
        fake_env(&mut show),
    )
    .unwrap();
    assert_eq!(shown, 1);
    assert!(link::is_open());
    assert!(
        link::take_work().is_empty(),
        "the old `Closed` ran inside `open_now`, before the new open"
    );
    // The app's turn for the messages of the old close finds nothing left.
    sync_with(&mut h.launcher, told);
    assert!(h.launcher.open, "the reopened panel is still open");
}

#[test]
fn an_open_the_popup_refuses_leaves_nothing_open() {
    let mut h = Harness::new(&enabled());
    let mut show = |_: Box<dyn Content>| Err("no window".to_owned());
    let r = open_now(
        &mut h.launcher,
        &enabled(),
        Some(SCREEN),
        Some(3),
        fake_env(&mut show),
    );
    assert_eq!(r, Err("no window".to_owned()));
    assert!(!link::is_open());
    assert!(!h.launcher.open);
    assert_eq!(calls(|c| c.panel_open.clone()), vec![true, false]);
}

#[test]
fn a_pin_move_from_the_panel_is_the_launchers_intent() {
    let mut f = Fixture::new(Spec {
        pins: vec![super::testutil::tile("a"), super::testutil::tile("b")],
        ..Spec::default()
    });
    let o = f.panel.session.move_pin(0, 1);
    assert_eq!(o.intents, vec![Intent::MovePin { from: 0, to: 1 }]);
}
