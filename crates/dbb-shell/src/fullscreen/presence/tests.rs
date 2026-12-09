use std::cell::Cell;
use std::rc::Rc;

use windows::Win32::Foundation::LPARAM;

use super::*;

/// A frame clock that only counts the holds.
#[derive(Clone, Default)]
struct Clock(Rc<Cell<i32>>);

impl ClockControl for Clock {
    fn acquire(&self) {
        self.0.set(self.0.get() + 1);
    }
    fn release(&self) {
        self.0.set(self.0.get() - 1);
    }
    fn ack(&self, _: LPARAM) -> bool {
        true
    }
}

/// 100 ns units: a share of the 200 ms of the slide.
fn at(share: f64) -> i64 {
    (2_000_000.0 * share) as i64
}

fn bar(on: bool) -> (Presence<Clock>, Clock) {
    let clock = Clock::default();
    (Presence::new(clock.clone(), on, 1.0), clock)
}

/// Frames until the run ends (the first starts it), the last outcome.
fn run_out(p: &mut Presence<Clock>, from: i64) -> Outcome {
    let mut last = Outcome::Idle;
    for i in 0..=20 {
        last = p.on_frame(from + at(f64::from(i) / 10.0), 0);
        if matches!(last, Outcome::Arrived(_)) {
            break;
        }
    }
    last
}

/// A bar that is topmost at rest.
fn up(on: bool) -> (Presence<Clock>, Clock) {
    let (mut p, c) = bar(on);
    assert!(p.settle(true, None, true));
    (p, c)
}

#[test]
fn a_summon_in_starts_out_of_sight_comes_to_one_and_holds_the_clock_only_while_it_runs() {
    let (mut p, clock) = bar(true);
    assert!(p.settle(true, Some(Move::In), true), "topmost at once");
    assert!(p.is_running() && !p.is_going());
    assert_eq!(p.value(), 0.0, "out of sight when it goes on top");
    assert_eq!(clock.0.get(), 1);
    assert_eq!(p.on_frame(0, 0), Outcome::Draw);
    let mid = p.on_frame(at(0.5), 0);
    assert_eq!(mid, Outcome::Draw);
    assert!(
        p.value() > 0.5 && p.value() < 1.0,
        "ease-out: past half at half the time"
    );
    assert_eq!(run_out(&mut p, at(0.5)), Outcome::Arrived(Move::In));
    assert_eq!((p.value(), p.is_running(), clock.0.get()), (1.0, false, 0));
    assert!(p.settle(true, None, true), "it stays topmost");
}

#[test]
fn a_summon_out_keeps_the_bar_topmost_until_the_run_ends() {
    let (mut p, clock) = up(true);
    assert!(p.settle(false, Some(Move::Out), true), "the drop waits");
    assert!(p.is_going() && p.is_running());
    assert_eq!(p.value(), 1.0, "it starts where it stands");
    assert_eq!(p.on_frame(0, 0), Outcome::Draw);
    assert_eq!(p.on_frame(at(0.5), 0), Outcome::Draw);
    // A layout pass that says the same again changes nothing.
    assert!(p.settle(false, None, true) && p.is_going());
    assert!(p.value() < 1.0 && p.value() > 0.0);
    assert_eq!(run_out(&mut p, at(0.5)), Outcome::Arrived(Move::Out));
    assert!(!p.settle(false, None, true), "topmost drops after the run");
    assert_eq!((p.value(), p.is_running(), clock.0.get()), (1.0, false, 0));
}

#[test]
fn a_run_turned_round_goes_back_from_where_it_is() {
    let (mut p, _) = bar(true);
    p.settle(true, Some(Move::In), true);
    p.on_frame(0, 0);
    p.on_frame(at(0.4), 0);
    let here = p.value();
    assert!(here > 0.0 && here < 1.0);
    // The cursor left during the slide in.
    assert!(p.settle(false, Some(Move::Out), true));
    assert!(p.is_going());
    assert_eq!(p.value(), here, "no jump");
    p.on_frame(at(0.5), 0);
    p.on_frame(at(0.7), 0);
    let lower = p.value();
    assert!(lower < here, "it goes down from there: {lower} < {here}");
    // And back in again during the slide out.
    assert!(p.settle(true, Some(Move::In), true));
    assert!(!p.is_going());
    assert_eq!(p.value(), lower, "no jump");
    assert_eq!(run_out(&mut p, at(0.7)), Outcome::Arrived(Move::In));
    assert_eq!(p.value(), 1.0);
}

#[test]
fn a_turn_round_close_to_its_end_still_takes_a_moment() {
    let (mut p, _) = bar(true);
    p.settle(true, Some(Move::In), true);
    p.on_frame(0, 0);
    p.on_frame(at(0.02), 0);
    assert!(p.value() < 0.2, "the bar is hardly in");
    p.settle(false, Some(Move::Out), true);
    assert_eq!(p.on_frame(at(0.02), 0), Outcome::Draw);
    assert_eq!(
        p.on_frame(at(0.1), 0),
        Outcome::Draw,
        "a run of a fifth of the slide at least, not a jump"
    );
    assert_eq!(p.on_frame(at(0.25), 0), Outcome::Arrived(Move::Out));
}

#[test]
fn with_motion_off_everything_is_instant() {
    let (mut p, clock) = bar(false);
    assert!(p.settle(true, Some(Move::In), true));
    assert_eq!((p.value(), p.is_running(), clock.0.get()), (1.0, false, 0));
    assert!(
        !p.settle(false, Some(Move::Out), true),
        "the drop is at once"
    );
    assert!(!p.is_running());
}

#[test]
fn a_fullscreen_app_that_is_no_summon_is_instant() {
    let (mut p, clock) = up(true);
    assert!(!p.settle(false, None, true), "a game starts: the bars drop");
    assert!(!p.is_running() && clock.0.get() == 0);
    assert!(
        p.settle(true, None, true),
        "the game ends: the bars come back"
    );
    assert!(!p.is_running() && p.value() == 1.0);
}

#[test]
fn a_bar_that_was_not_on_top_has_nothing_to_slide_out() {
    let (mut p, _) = bar(true);
    assert!(!p.settle(false, Some(Move::Out), true));
    assert!(!p.is_running());
}

#[test]
fn a_dock_with_its_own_reveal_comes_up_at_once_but_goes_with_the_run() {
    let (mut p, _) = bar(true);
    assert!(p.settle(true, Some(Move::In), false));
    assert!(!p.is_running() && p.value() == 1.0);
    assert!(p.settle(false, Some(Move::Out), false));
    assert!(p.is_going());
}

#[test]
fn a_run_goes_on_through_a_layout_pass_but_not_through_a_contradiction() {
    let (mut p, _) = bar(true);
    p.settle(true, Some(Move::In), true);
    assert!(p.settle(true, None, true) && p.is_running());
    // A fullscreen app starts that is no move of the summon: instant.
    assert!(!p.settle(false, None, true));
    assert!(!p.is_running() && p.value() == 1.0);
}

#[test]
fn motion_going_off_ends_the_run_where_it_was_going() {
    let (mut p, clock) = up(true);
    p.settle(false, Some(Move::Out), true);
    assert_eq!(clock.0.get(), 1);
    assert_eq!(p.set_enabled(false), Some(Move::Out));
    assert!(!p.is_running() && clock.0.get() == 0);
    assert!(!p.settle(false, None, true), "the drop follows");
    assert_eq!(p.set_enabled(true), None);
}

#[test]
fn a_frame_with_no_run_does_nothing() {
    let (mut p, _) = up(true);
    assert_eq!(p.on_frame(0, 0), Outcome::Idle);
}

#[test]
fn the_frame_limit_skips_ticks_of_a_run_and_never_the_one_that_ends_it() {
    let (mut p, _) = bar(true);
    // A quarter of a 60 Hz refresh: every fourth tick draws.
    p.set_limit(0.25, 60);
    p.settle(true, Some(Move::In), true);
    let period = 166_667;
    let mut outcomes = Vec::new();
    for i in 0..12 {
        outcomes.push(p.on_frame(i * period, period));
    }
    assert_eq!(outcomes[0], Outcome::Draw, "the first tick draws at once");
    assert!(outcomes[1..4].iter().all(|o| *o == Outcome::Skip));
    assert_eq!(outcomes[4], Outcome::Draw);
    assert_eq!(run_out(&mut p, 12 * period), Outcome::Arrived(Move::In));
}

#[test]
fn the_shift_is_none_at_one_and_a_whole_travel_at_zero() {
    assert_eq!(shift(1.0, 40.0, false), 0.0);
    assert_eq!(shift(0.0, 40.0, false), -40.0, "the top bar goes up");
    assert_eq!(shift(0.0, 40.0, true), 40.0, "the dock goes down");
    assert_eq!(shift(0.5, 40.0, true), 20.0);
    assert_eq!(shift(2.0, 40.0, true), 0.0);
}
