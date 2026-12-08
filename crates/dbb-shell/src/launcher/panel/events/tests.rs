use dbb_launcher::intent::{Intent, Power};
use dbb_launcher::view::FooterItem;

use super::*;
use crate::launcher::panel::link::{self, Work};
use crate::launcher::panel::testutil::{calls, facts, tile, Fixture, Spec};
use crate::popup::{Content, TimerRequest};

const VK_RETURN: u32 = 0x0D;
const VK_LEFT: u32 = 0x25;
const ESC: u32 = VK_ESCAPE;

fn typed_all(f: &mut Fixture, text: &str) {
    for c in text.chars() {
        f.panel.on_event(Event::Char(c));
    }
}

fn press(f: &mut Fixture, vk: u32) -> Reply {
    f.panel.on_event(Event::Key(vk))
}

fn centre(r: dbb_launcher::layout::RectI) -> (i32, i32) {
    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

fn click(f: &mut Fixture, at: (i32, i32)) -> Reply {
    let (x, y) = at;
    f.panel.on_event(Event::MouseMove { x, y });
    f.panel.on_event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    f.panel.on_event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

#[test]
fn a_held_enter_reaches_the_session_as_a_repeat() {
    let mut f = Fixture::new(Spec::default());
    typed_all(&mut f, "restart");
    f.at(10);
    let r = f.panel.on_event(Event::KeyRepeat(VK_RETURN));
    assert!(!r.redraw && !r.close, "a repeated Enter is ignored");
    assert!(!f.panel.session.view().rows[0].armed, "it never arms");
    assert!(link::take_work().is_empty());
    // The same key as a first press arms: the repeat flag is what made the difference.
    press(&mut f, VK_RETURN);
    assert!(f.panel.session.view().rows[0].armed);
}

#[test]
fn a_held_esc_clears_the_query_at_most_once_and_never_closes() {
    let mut f = Fixture::new(Spec::default());
    typed_all(&mut f, "note");
    let r = f.panel.on_event(Event::KeyRepeat(ESC));
    assert!(
        !r.close && f.panel.session.view().query == "note",
        "ignored"
    );
    assert!(!press(&mut f, ESC).close, "the first Esc clears the query");
    assert_eq!(f.panel.session.view().query, "");
    assert!(
        !f.panel.on_event(Event::KeyRepeat(ESC)).close,
        "a held Esc does not close"
    );
    assert!(press(&mut f, ESC).close, "the second Esc closes");
}

#[test]
fn a_pick_closes_with_the_foreground_left_to_what_it_opens() {
    let mut f = Fixture::new(Spec::default());
    typed_all(&mut f, "notepad");
    assert!(!f.panel.gives_foreground());
    let r = press(&mut f, VK_RETURN);
    assert!(r.close, "no motion: closes at once");
    assert!(f.panel.gives_foreground());
    assert_eq!(
        calls(|c| c.allowed),
        1,
        "the foreground is allowed on the UI thread, before the close"
    );
    let work = link::take_work();
    let [Work::Intents(intents)] = &work[..] else {
        panic!("{work:?}");
    };
    assert!(matches!(intents.last(), Some(Intent::Open { key, .. }) if key == "app:notepad"));
}

#[test]
fn a_power_pick_closes_and_gives_the_foreground_back_to_the_user() {
    let mut f = Fixture::new(Spec::default());
    typed_all(&mut f, "lock");
    assert!(press(&mut f, VK_RETURN).close);
    assert!(!f.panel.gives_foreground(), "nothing was started");
    assert_eq!(calls(|c| c.allowed), 0);
    assert_eq!(
        link::take_work(),
        vec![Work::Intents(vec![Intent::Power(Power::Lock)])]
    );
}

#[test]
fn the_footers_windows_start_leaves_its_intent_and_closes() {
    let mut f = Fixture::new(Spec::default());
    let at = centre(f.panel.geo.footer_rect(FooterItem::WindowsStart));
    assert!(click(&mut f, at).close);
    assert!(f.panel.gives_foreground());
    assert_eq!(
        link::take_work(),
        vec![Work::Intents(vec![Intent::WindowsStart])]
    );
}

#[test]
fn the_timer_follows_what_the_session_says() {
    let mut f = Fixture::new(Spec {
        facts: dbb_launcher::catalog::Facts {
            file_search: true,
            ..facts()
        },
        ..Spec::default()
    });
    f.at(1_000);
    typed_all(&mut f, "not");
    let r = f.panel.on_event(Event::Char('e'));
    assert_eq!(
        r.timer,
        TimerRequest::Arm(100),
        "the files debounce: Start(100) arms"
    );
    // The timer fires: the host killed it; the session sends its query and waits for the answer.
    f.at(1_100);
    let r = f.panel.on_event(Event::Timer);
    assert!(
        matches!(&link::take_work()[..], [Work::Intents(i)] if matches!(i[..], [Intent::FileQuery { .. }]))
    );
    assert_eq!(
        r.timer,
        TimerRequest::Arm(5_000),
        "restarted for the answer's safety net"
    );
    // The pointer over nothing changes nothing: Keep.
    f.at(1_200);
    assert_eq!(
        f.panel.on_event(Event::MouseMove { x: 5, y: 5 }).timer,
        TimerRequest::Keep
    );
}

#[test]
fn the_arming_timer_is_started_then_stopped_when_another_key_disarms() {
    let mut f = Fixture::new(Spec::default());
    typed_all(&mut f, "restart");
    f.at(100);
    let armed = press(&mut f, VK_RETURN);
    assert_eq!(
        armed.timer,
        TimerRequest::Arm(3_000),
        "Start: the arming window"
    );
    f.at(200);
    let disarmed = press(&mut f, VK_LEFT);
    assert_eq!(disarmed.timer, TimerRequest::Cancel, "Stop: nothing is due");
    assert!(link::take_work().is_empty());
}

#[test]
fn a_forced_power_action_is_left_for_the_launcher_once_after_two_fresh_actions() {
    let mut f = Fixture::new(Spec::default());
    // The panel reopens after a refusal: the "... anyway" row, selected and not armed.
    let session = std::mem::replace(
        &mut f.panel.session,
        dbb_launcher::session::Session::new(
            crate::launcher::panel::testutil::catalog(),
            Vec::new(),
            Vec::new(),
            String::new(),
            facts(),
        ),
    );
    let (session, _) = session.with_refusal(
        Power::Restart,
        dbb_launcher::session::Refusal::OthersSignedIn,
        0,
    );
    f.panel.session = session;
    f.panel.refresh();
    assert!(!f.panel.session.view().rows[0].armed);

    // An Enter that was on its way as the panel opened, and the keys held down, change nothing.
    f.at(1);
    assert!(!f.panel.on_event(Event::KeyRepeat(VK_RETURN)).redraw);
    assert!(link::take_work().is_empty());
    // The first fresh Enter arms; the second one after the confirm delay forces.
    f.at(10);
    press(&mut f, VK_RETURN);
    assert!(f.panel.session.view().rows[0].armed && link::take_work().is_empty());
    f.at(300);
    assert!(
        !press(&mut f, VK_RETURN).close,
        "too soon: a double press only arms"
    );
    f.at(800);
    assert!(press(&mut f, VK_RETURN).close);
    assert_eq!(link::take_work(), vec![Work::Forced(Power::Restart)]);
}

#[test]
fn ctrl_v_reads_the_clipboard_on_a_worker_and_the_text_arrives_later() {
    let mut f = Fixture::new(Spec::default());
    calls(|c| c.ctrl = true);
    press(&mut f, 0x56);
    f.panel.on_event(Event::KeyRepeat(0x56));
    assert_eq!(calls(|c| c.paste), 1, "once, not for the repeats");
    assert_eq!(f.panel.session.view().query, "", "nothing is typed yet");
    link::paste_slot().finish(Some("hello world".to_owned()));
    let r = f.panel.on_external();
    assert!(r.redraw);
    assert_eq!(f.panel.session.view().query, "hello world");
}

#[test]
fn new_data_from_the_launcher_reaches_the_session_once() {
    let mut f = Fixture::new(Spec::default());
    assert!(f.panel.session.view().tiles.is_empty());
    let mut d = f.panel.applied.clone();
    d.pins = vec![tile("a"), tile("b")];
    link::baseline(f.panel.applied.clone());
    assert!(link::publish(d));
    let r = f.panel.on_external();
    assert!(r.redraw);
    assert_eq!(f.panel.session.view().tiles.len(), 2);
    assert!(!f.panel.on_external().redraw, "nothing new");
}

#[test]
fn a_press_outside_the_glass_but_inside_the_window_closes_the_panel() {
    let mut f = Fixture::new(Spec::default());
    let glass = f.panel.geo.glass();
    let max = f.panel.geo.max_glass();
    assert!(
        glass.bottom < max.bottom,
        "the empty glass is shorter than the window's"
    );
    let below = (centre(glass).0, (glass.bottom + max.bottom) / 2);
    let r = f.panel.on_event(Event::MouseDown {
        x: below.0,
        y: below.1,
        primary: true,
    });
    assert!(r.close);
    let inside = f.panel.on_event(Event::MouseDown {
        x: glass.left + 5,
        y: glass.top + 5,
        primary: true,
    });
    assert!(!inside.close);
}

#[test]
fn the_wheel_scrolls_by_whole_notches() {
    let mut f = Fixture::new(Spec::default());
    typed_all(&mut f, "e");
    let r = f.panel.on_event(Event::Wheel {
        x: 0,
        y: 0,
        delta: -60,
    });
    assert!(!r.redraw, "half a notch: nothing yet");
    assert_eq!(f.panel.wheel, -60);
    f.panel.on_event(Event::Wheel {
        x: 0,
        y: 0,
        delta: -60,
    });
    assert_eq!(f.panel.wheel, 0);
}

#[test]
fn the_caret_follows_the_typing_and_the_host_is_told_where() {
    let mut f = Fixture::new(Spec::default());
    let start = f.panel.caret().unwrap();
    typed_all(&mut f, "note");
    let after = f.panel.caret().unwrap();
    assert_eq!(after.left - start.left, 40, "ten pixels a character");
    assert_eq!(after.bottom - after.top, start.bottom - start.top);
    assert!(f.panel.wants_text());
}

#[test]
fn a_long_query_scrolls_so_the_caret_stays_in_the_field() {
    let mut f = Fixture::new(Spec::default());
    typed_all(&mut f, &"x".repeat(120));
    let field = f.panel.geo.field();
    let caret = f.panel.caret().unwrap();
    assert!(caret.right <= field.right && caret.left >= f.panel.geo.text_left());
    assert!(f.panel.field.start > 0, "the first characters scrolled out");
}

#[test]
fn a_tile_dragged_over_another_drops_as_a_move_and_esc_cancels_it() {
    let mut f = Fixture::new(Spec {
        pins: vec![tile("a"), tile("b"), tile("c")],
        ..Spec::default()
    });
    let rect = |f: &Fixture, i| f.panel.geo.tile_rect(i).unwrap();
    let from = centre(rect(&f, 0));
    let to = centre(rect(&f, 2));
    let drag = |f: &mut Fixture, to: (i32, i32)| {
        f.panel.on_event(Event::MouseDown {
            x: from.0,
            y: from.1,
            primary: true,
        });
        f.panel.on_event(Event::MouseMove {
            x: from.0 + 20,
            y: from.1,
        });
        f.panel.on_event(Event::MouseMove { x: to.0, y: to.1 });
    };
    // Cancelled: the pointer comes back and Esc ends the drag; nothing is left for the launcher.
    drag(&mut f, to);
    assert!(f.panel.drag.dragging());
    let r = press(&mut f, ESC);
    assert!(
        r.redraw && !r.close,
        "Esc ends the drag first, the panel stays"
    );
    assert!(!f.panel.drag.dragging());
    f.panel.on_event(Event::MouseUp {
        x: to.0,
        y: to.1,
        primary: true,
    });
    assert!(link::take_work().is_empty(), "the order is untouched");
    // Dropped: a move of tile 0 to place 2.
    drag(&mut f, to);
    f.panel.on_event(Event::MouseUp {
        x: to.0,
        y: to.1,
        primary: true,
    });
    assert_eq!(
        link::take_work(),
        vec![Work::Intents(vec![Intent::MovePin { from: 0, to: 2 }])]
    );
    assert_eq!(f.panel.session.view().tiles[2].name, "a");
}

fn down(f: &mut Fixture, at: (i32, i32)) {
    f.panel.on_event(Event::MouseDown {
        x: at.0,
        y: at.1,
        primary: true,
    });
}

fn up(f: &mut Fixture, at: (i32, i32)) -> Reply {
    f.panel.on_event(Event::MouseUp {
        x: at.0,
        y: at.1,
        primary: true,
    })
}

fn move_to(f: &mut Fixture, at: (i32, i32)) {
    f.panel.on_event(Event::MouseMove { x: at.0, y: at.1 });
}

#[test]
fn a_tile_dragged_and_dropped_on_its_own_place_is_not_opened() {
    let mut f = Fixture::new(Spec {
        pins: vec![tile("a"), tile("b")],
        ..Spec::default()
    });
    let from = centre(f.panel.geo.tile_rect(0).unwrap());
    down(&mut f, from);
    move_to(&mut f, (from.0 + 30, from.1));
    assert!(f.panel.drag.dragging());
    move_to(&mut f, from);
    let r = up(&mut f, from);
    assert!(!r.close && r.redraw, "the lifted tile is put down");
    assert!(link::take_work().is_empty(), "no move and no open");
    assert!(!f.panel.gives_foreground());
    // A plain click on the same tile still opens it.
    click(&mut f, from);
    assert!(
        matches!(&link::take_work()[..], [Work::Intents(i)] if matches!(i.last(), Some(Intent::Open { .. })))
    );
}

#[test]
fn new_pins_end_a_drag_and_its_release_moves_nothing() {
    let mut f = Fixture::new(Spec {
        pins: vec![tile("a"), tile("b"), tile("c")],
        ..Spec::default()
    });
    let from = centre(f.panel.geo.tile_rect(0).unwrap());
    let to = centre(f.panel.geo.tile_rect(2).unwrap());
    down(&mut f, from);
    move_to(&mut f, (from.0 + 30, from.1));
    move_to(&mut f, to);
    assert!(f.panel.drag.dragging());
    let mut d = f.panel.applied.clone();
    d.pins = vec![tile("a"), tile("b"), tile("c"), tile("d")];
    link::baseline(f.panel.applied.clone());
    assert!(link::publish(d));
    assert!(f.panel.on_external().redraw);
    assert!(!f.panel.drag.dragging() && f.panel.pressed.is_none());
    up(&mut f, to);
    assert!(
        link::take_work().is_empty(),
        "the drag of the old list is over"
    );
}

#[test]
fn new_pins_leave_a_press_on_another_control_alone() {
    let mut f = Fixture::new(Spec {
        pins: vec![tile("a")],
        ..Spec::default()
    });
    let power = centre(f.panel.geo.footer_rect(FooterItem::Power));
    down(&mut f, power);
    let held = f.panel.pressed;
    assert!(matches!(held, Some(Press::Control(Focus::Footer(_)))));
    let mut d = f.panel.applied.clone();
    d.pins = vec![tile("a"), tile("b")];
    link::baseline(f.panel.applied.clone());
    assert!(link::publish(d));
    f.panel.on_external();
    assert_eq!(f.panel.session.view().tiles.len(), 2);
    assert_eq!(f.panel.pressed, held, "no tile number is held: it stays");
}

#[test]
fn a_paste_and_data_that_arrive_during_the_close_motion_are_dropped() {
    let mut f = Fixture::new(Spec {
        animate: true,
        ..Spec::default()
    });
    calls(|c| c.ctrl = true);
    press(&mut f, 0x56);
    assert_eq!(calls(|c| c.paste), 1);
    calls(|c| c.ctrl = false);
    press(&mut f, VK_ESCAPE);
    assert!(f.panel.motion.closing(), "Esc starts the close motion");
    // What the link holds for this open (the test's stand-in for `open`'s `baseline`), then the late arrivals.
    link::baseline(f.panel.applied.clone());
    link::paste_slot().finish(Some("late".to_owned()));
    let mut d = f.panel.applied.clone();
    d.pins = vec![tile("a")];
    assert!(link::publish(d));
    let r = f.panel.on_external();
    assert!(!r.redraw && !r.close);
    assert_eq!(f.panel.session.view().query, "", "nothing is typed");
    assert!(f.panel.session.view().tiles.is_empty(), "no data applied");
    assert_eq!(link::take_paste(), None, "the paste is gone");
    assert!(link::take_data().is_none(), "the data is gone");
}

#[test]
fn only_a_session_call_that_takes_the_clock_moves_last_clock() {
    let mut f = Fixture::new(Spec::default());
    f.at(5);
    typed_all(&mut f, "a");
    assert_eq!(f.panel.last_clock, 5);
    // A press on a control, the pointer moving and a caret blink call no clocked session method.
    f.at(900);
    let power = centre(f.panel.geo.footer_rect(FooterItem::Power));
    down(&mut f, power);
    assert!(f.panel.pressed.is_some());
    assert_eq!(f.panel.last_clock, 5);
    // A key does take it.
    press(&mut f, VK_LEFT);
    assert_eq!(f.panel.last_clock, 900);
}

#[test]
fn a_press_below_the_shorter_glass_closes_with_the_close_motion() {
    let mut f = Fixture::new(Spec {
        animate: true,
        ..Spec::default()
    });
    let (glass, max) = (f.panel.geo.glass(), f.panel.geo.max_glass());
    let below = (centre(glass).0, (glass.bottom + max.bottom) / 2);
    let r = f.panel.on_event(Event::MouseDown {
        x: below.0,
        y: below.1,
        primary: true,
    });
    assert!(!r.close && r.redraw, "the 90 ms motion runs first");
    assert!(f.panel.motion.closing());
    // Without a motion the same press closes at once.
    let mut g = Fixture::new(Spec::default());
    let r = g.panel.on_event(Event::MouseDown {
        x: below.0,
        y: below.1,
        primary: true,
    });
    assert!(r.close);
}

#[test]
fn a_lost_capture_ends_a_press_and_a_drag() {
    let mut f = Fixture::new(Spec {
        pins: vec![tile("a"), tile("b")],
        ..Spec::default()
    });
    let from = centre(f.panel.geo.tile_rect(0).unwrap());
    f.panel.on_event(Event::MouseDown {
        x: from.0,
        y: from.1,
        primary: true,
    });
    f.panel.on_event(Event::MouseMove {
        x: from.0 + 30,
        y: from.1,
    });
    assert!(f.panel.drag.dragging());
    assert!(f.panel.on_event(Event::CaptureLost).redraw);
    assert!(!f.panel.drag.dragging() && f.panel.pressed.is_none());
}
