use super::*;
use std::cell::{Cell, RefCell};

/// The token the test confirmation was "made" with.
const TOKEN: u64 = 7;

thread_local! {
    static CLOCK: Cell<Option<Instant>> = const { Cell::new(None) };
    static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
    static ANSWERS: RefCell<Vec<Answer>> = const { RefCell::new(Vec::new()) };
}

/// A clock that only moves when the test says so.
fn now() -> Instant {
    CLOCK.with(|c| c.get().expect("the test set the clock"))
}

fn set_now(at: Instant) {
    CLOCK.with(|c| c.set(Some(at)));
}

fn deadline() -> Option<Instant> {
    DEADLINE.with(Cell::get)
}

fn set_deadline(at: Option<Instant>) {
    DEADLINE.with(|d| d.set(at));
}

fn tell(answer: Answer) {
    ANSWERS.with(|a| a.borrow_mut().push(answer));
}

/// The answers given so far.
fn answers() -> Vec<Answer> {
    ANSWERS.with(|a| a.borrow().clone())
}

/// Half an em per character: no GDI (measuring on parallel test threads is not stable).
fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
    (
        s.chars().count() as i32 * style.px as i32 / 2 + 4,
        style.px as i32 + 5,
    )
}

fn work() -> Rect {
    Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    }
}

fn hooks() -> Hooks {
    Hooks {
        now,
        deadline,
        answer: tell,
    }
}

/// A confirmation with 15 s to go.
fn confirm() -> (Confirm, Instant) {
    let t0 = Instant::now();
    set_now(t0);
    set_deadline(Some(t0 + Duration::from_secs(15)));
    ANSWERS.with(|a| a.borrow_mut().clear());
    (Confirm::with(work(), 96, TOKEN, hooks(), fixed_measure), t0)
}

fn centre(c: &Confirm, r: IRect) -> (i32, i32) {
    let [x, y] = r.centre();
    (c.glass.left + x as i32, c.glass.top + y as i32)
}

fn click(c: &mut Confirm, r: IRect) -> Reply {
    let (x, y) = centre(c, r);
    c.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    c.event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

#[test]
fn the_countdown_counts_whole_seconds_up_and_ends_at_zero() {
    let ms = Duration::from_millis;
    assert_eq!(countdown_text(Duration::from_secs(15)), "Reverting in 15 s");
    assert_eq!(countdown_text(ms(14_001)), "Reverting in 15 s");
    assert_eq!(countdown_text(ms(14_000)), "Reverting in 14 s");
    assert_eq!(countdown_text(ms(1)), "Reverting in 1 s");
    assert_eq!(countdown_text(Duration::ZERO), "Reverting now");
}

#[test]
fn the_layout_holds_the_text_and_two_buttons_inside_the_glass() {
    let l = Layout::new(96, 200, 60);
    for r in [l.title, l.line, l.revert, l.keep] {
        assert!(r.x >= 0 && r.y >= 0 && r.x + r.w <= l.w && r.y + r.h <= l.h);
    }
    assert!(l.revert.x + l.revert.w < l.keep.x, "Revert left of Keep");
    assert_eq!(l.keep.x + l.keep.w, l.w - 14);
    assert!(l.line.y >= l.title.y + l.title.h && l.revert.y >= l.line.y + l.line.h);
    assert_eq!(l.button_at(l.keep.x + 1, l.keep.y + 1), Some(Button::Keep));
    assert_eq!(
        l.button_at(l.revert.x + 1, l.revert.y + 1),
        Some(Button::Revert)
    );
    assert_eq!(l.button_at(0, 0), None);
    // Long text widens it; 200 % doubles it.
    assert!(Layout::new(96, 500, 60).w > l.w);
    assert!(Layout::new(192, 200, 60).h > l.h);
}

#[test]
fn it_opens_at_the_centre_of_the_work_area_with_the_focus_on_keep() {
    let (c, _) = confirm();
    let mid_x = (c.glass.left + c.glass.right) / 2;
    let mid_y = (c.glass.top + c.glass.bottom) / 2;
    assert!((mid_x - 960).abs() <= 1 && (mid_y - 520).abs() <= 1);
    assert_eq!(c.focus, Button::Keep);
    // On a small work area it stays inside it.
    let tiny = Rect {
        left: 100,
        top: 100,
        right: 200,
        bottom: 150,
    };
    let small = Confirm::with(tiny, 96, TOKEN, hooks(), fixed_measure);
    assert_eq!((small.glass.left, small.glass.top), (100, 100));
}

#[test]
fn enter_keeps_and_escape_reverts_and_each_answers_once() {
    let (mut c, _) = confirm();
    let r = c.event(Event::Key(VK_RETURN));
    assert!(r.close);
    assert_eq!(answers(), [Answer::Keep]);
    // Nothing more is told, whatever comes next.
    c.event(Event::Key(VK_ESCAPE));
    c.closed(CloseReason::Content);
    c.closed(CloseReason::Dismissed);
    assert_eq!(answers().len(), 1);

    let (mut c, _) = confirm();
    assert!(c.event(Event::Key(VK_ESCAPE)).close);
    assert_eq!(answers(), [Answer::Revert]);
}

#[test]
fn tab_and_the_arrows_move_the_focus_and_enter_presses_it() {
    let (mut c, _) = confirm();
    let r = c.event(Event::Key(VK_TAB));
    assert!(r.redraw && !r.close);
    assert_eq!(c.focus, Button::Revert);
    c.event(Event::Key(VK_RIGHT));
    assert_eq!(c.focus, Button::Keep);
    c.event(Event::Key(VK_LEFT));
    assert_eq!(c.focus, Button::Revert);
    assert!(c.event(Event::Key(VK_SPACE)).close);
    assert_eq!(answers(), [Answer::Revert]);
    let (mut c, _) = confirm();
    let r = c.event(Event::Key(0x41));
    assert!(!r.close && !r.redraw);
}

#[test]
fn the_buttons_answer_a_click_that_ends_on_them() {
    let (mut c, _) = confirm();
    let keep = c.layout.keep;
    assert!(click(&mut c, keep).close);
    assert_eq!(answers(), [Answer::Keep]);
    let (mut c, _) = confirm();
    let revert = c.layout.revert;
    assert!(click(&mut c, revert).close);
    assert_eq!(answers(), [Answer::Revert]);
}

#[test]
fn a_press_that_leaves_its_button_is_no_answer() {
    let (mut c, _) = confirm();
    let (x, y) = centre(&c, c.layout.keep);
    c.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    let (ox, oy) = centre(&c, c.layout.revert);
    let r = c.event(Event::MouseUp {
        x: ox,
        y: oy,
        primary: true,
    });
    assert!(!r.close && r.redraw);
    // The other buttons of the mouse press nothing.
    c.event(Event::MouseDown {
        x,
        y,
        primary: false,
    });
    assert_eq!(c.pressed, None);
    c.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    c.event(Event::CaptureLost);
    assert_eq!(c.pressed, None);
    assert!(answers().is_empty());
}

#[test]
fn the_hover_lights_the_button_under_the_pointer() {
    let (mut c, _) = confirm();
    let (x, y) = centre(&c, c.layout.revert);
    assert!(c.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(c.hover, Some(Button::Revert));
    assert!(!c.event(Event::MouseMove { x, y }).redraw);
    assert!(c.event(Event::MouseMove { x: -5, y: -5 }).redraw);
    assert_eq!(c.hover, None);
}

#[test]
fn the_timer_ticks_each_second_and_stops_at_zero() {
    let (mut c, t0) = confirm();
    assert_eq!(c.opened(), TimerRequest::Arm(1000));
    set_now(t0 + Duration::from_secs(1));
    let r = c.event(Event::Timer);
    assert!(r.redraw && !r.close);
    assert_eq!(r.timer, TimerRequest::Arm(1000));
    assert_eq!(countdown_text(c.remaining()), "Reverting in 14 s");
    set_now(t0 + Duration::from_secs(15));
    let r = c.event(Event::Timer);
    assert_eq!(r.timer, TimerRequest::Cancel);
    assert_eq!(countdown_text(c.remaining()), "Reverting now");
    // The popup never reverts by itself: the app's timer does.
    assert!(!r.close);
}

#[test]
fn the_countdown_reads_the_apps_deadline_and_is_zero_when_nothing_waits() {
    let (c, t0) = confirm();
    assert_eq!(c.remaining(), Duration::from_secs(15));
    set_deadline(Some(t0 + Duration::from_secs(40)));
    assert_eq!(
        c.remaining(),
        Duration::from_secs(40),
        "the app's timer decides"
    );
    set_deadline(None);
    assert_eq!(c.remaining(), Duration::ZERO);
}

#[test]
fn a_hidden_popup_stops_its_tick_and_a_shown_one_starts_it() {
    let (mut c, _) = confirm();
    assert_eq!(c.visibility(false), TimerRequest::Cancel);
    assert_eq!(c.visibility(true), TimerRequest::Arm(1000));
}

#[test]
fn display_changes_are_expected_while_the_revert_is_pending_and_the_question_open() {
    let (mut c, t0) = confirm();
    assert!(c.expects_system_change(None));
    assert!(c.expects_system_change(Some(144)));
    // Past the deadline the app still holds the change until its revert starts.
    set_now(t0 + Duration::from_secs(20));
    assert!(c.expects_system_change(None));
    // The change is kept or reverted: nothing is pending any more.
    set_deadline(None);
    assert!(!c.expects_system_change(None));
    set_deadline(Some(t0 + Duration::from_secs(15)));
    assert!(c.expects_system_change(None));
    c.event(Event::Key(VK_RETURN));
    assert!(!c.expects_system_change(None), "answered");
}

#[test]
fn an_outside_click_or_a_focus_loss_tells_the_app_so_it_can_reopen_the_question() {
    let (mut c, _) = confirm();
    c.closed(CloseReason::Dismissed);
    assert_eq!(answers(), [Answer::Dismissed(TOKEN)]);
    // Told once.
    c.closed(CloseReason::Dismissed);
    assert_eq!(answers().len(), 1);
    // Closed by an answer: nothing more.
    let (mut c, _) = confirm();
    c.event(Event::Key(VK_RETURN));
    c.closed(CloseReason::Content);
    assert_eq!(answers(), [Answer::Keep]);
}

#[test]
fn it_is_one_window_and_the_pinned_list_knows_it_by_its_id() {
    let (mut c, _) = confirm();
    assert_eq!(c.max_levels(), 1);
    let plans = c.plan();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].glass, c.glass);
    assert_eq!(c.pin_id(), Some("display-confirm"));
}
