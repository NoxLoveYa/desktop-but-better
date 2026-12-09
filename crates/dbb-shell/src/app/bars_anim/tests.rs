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

/// Frames until the run ends (the first starts it).
fn run_out(p: &mut Presence<Clock>) -> Outcome {
    let mut last = Outcome::Idle;
    for i in 0..=20 {
        last = p.on_frame(at(f64::from(i) / 10.0), 0);
        if matches!(last, Outcome::Arrived(_)) {
            break;
        }
    }
    last
}

#[test]
fn a_summon_in_is_out_of_sight_when_it_goes_on_top() {
    let (mut p, _) = bar(true);
    assert_eq!(settled(&mut p, true, Some(Move::In), true), (0.0, true));
    assert_eq!(run_out(&mut p), Outcome::Arrived(Move::In));
    assert_eq!(settled(&mut p, true, None, true), (1.0, true));
}

#[test]
fn a_summon_out_keeps_topmost_until_it_arrives_then_drops_and_shows_in_full() {
    let (mut p, _) = bar(true);
    assert_eq!(settled(&mut p, true, None, true), (1.0, true));
    assert_eq!(settled(&mut p, false, Some(Move::Out), true), (1.0, true));
    p.on_frame(0, 0);
    p.on_frame(at(0.5), 0);
    let (value, topmost) = settled(&mut p, false, None, true);
    assert!(topmost && value < 1.0, "on its way out, still on top");
    assert_eq!(run_out(&mut p), Outcome::Arrived(Move::Out));
    assert_eq!(settled(&mut p, false, None, true), (1.0, false));
}

#[test]
fn without_motion_or_a_move_the_bar_is_as_the_rule_says_at_once() {
    let (mut p, clock) = bar(false);
    assert_eq!(settled(&mut p, true, Some(Move::In), true), (1.0, true));
    assert_eq!(settled(&mut p, false, Some(Move::Out), true), (1.0, false));
    assert_eq!(clock.0.get(), 0, "nothing holds the clock");
    let (mut p, clock) = bar(true);
    assert_eq!(settled(&mut p, true, None, true), (1.0, true));
    assert_eq!(settled(&mut p, false, None, true), (1.0, false));
    assert_eq!(clock.0.get(), 0);
    // A summon-in of a dock that has its own reveal is not a run of ours.
    assert_eq!(settled(&mut p, true, Some(Move::In), false), (1.0, true));
    assert_eq!(clock.0.get(), 0);
}

#[test]
fn a_bar_has_a_motion_only_with_a_move_and_a_clock() {
    let clock = Clock::default();
    let mut bars = BarsAnim::<Clock>::default();
    assert!(bars.presence(1, true, None).is_none(), "no clock: instant");
    assert!(
        bars.presence(1, false, Some(&clock)).is_none(),
        "no move: instant"
    );
    assert!(bars.presence(1, true, Some(&clock)).is_some());
    assert!(
        bars.presence(1, false, None).is_some(),
        "once made it stays, move or not"
    );
}

#[test]
fn a_bar_that_is_gone_gives_the_clock_back_at_the_end_of_the_pass() {
    let clock = Clock::default();
    let mut bars = BarsAnim::<Clock> {
        on: true,
        ..Default::default()
    };
    for hwnd in [1, 2] {
        let p = bars.presence(hwnd, true, Some(&clock)).unwrap();
        assert_eq!(settled(p, true, Some(Move::In), true), (0.0, true));
    }
    assert_eq!(clock.0.get(), 2, "both runs hold the clock");
    bars.end_pass([2].into_iter());
    assert_eq!(clock.0.get(), 1, "the run of the bar that is gone let go");
    assert!(!bars.holds(1) && bars.bars.len() == 1);
    bars.end_pass([].into_iter());
    assert_eq!(clock.0.get(), 0);
    assert!(bars.bars.is_empty());
}
