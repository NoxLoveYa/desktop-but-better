use std::{cell::Cell, rc::Rc};

use super::*;

const D1: &str = "\\\\.\\DISPLAY1";
const D2: &str = "\\\\.\\DISPLAY2";

/// What a fake clock was asked.
#[derive(Default)]
struct Calls {
    acquired: Cell<u32>,
    released: Cell<u32>,
    stale: Cell<bool>,
}

#[derive(Clone, Default)]
struct Fake(Rc<Calls>);

impl ClockControl for Fake {
    fn acquire(&self) {
        self.0.acquired.set(self.0.acquired.get() + 1);
    }
    fn release(&self) {
        self.0.released.set(self.0.released.get() + 1);
    }
    fn ack(&self, _: LPARAM) -> bool {
        !self.0.stale.get()
    }
}

/// A frame period of a 240 Hz clock, in 100 ns.
const PERIOD: i64 = 41_666;

/// Runs `ticks` ticks of a motion whose content wants a redraw on `wants(i)` (tick `i` from 1); the last tick ends the run.
/// Returns the ticks the popup drew on.
fn run(pacer: &mut Pacer<Fake>, ticks: i64, wants: impl Fn(i64) -> bool) -> Vec<i64> {
    (1..=ticks)
        .filter(|&i| pacer.settle(i * PERIOD, PERIOD, i < ticks, wants(i)))
        .collect()
}

fn started(ratio: f32, hz: u32) -> (Pacer<Fake>, Fake) {
    let clock = Fake::default();
    let mut pacer = Pacer::new(clock.clone());
    pacer.follow(true, || (ratio, hz));
    (pacer, clock)
}

#[test]
fn nothing_is_held_or_asked_at_rest() {
    let clock = Fake::default();
    let mut pacer = Pacer::new(clock.clone());
    pacer.follow(false, || panic!("the rate is asked when a run starts only"));
    pacer.follow(false, || panic!("the rate is asked when a run starts only"));
    assert_eq!((clock.0.acquired.get(), clock.0.released.get()), (0, 0));
    assert!(!pacer.is_held());
}

#[test]
fn the_clock_is_taken_once_when_a_run_starts_and_given_back_once_when_it_ends() {
    let clock = Fake::default();
    let mut pacer = Pacer::new(clock.clone());
    pacer.follow(true, || (1.0, 0));
    pacer.follow(true, || panic!("a run on is not started again"));
    assert!(pacer.is_held());
    assert_eq!((clock.0.acquired.get(), clock.0.released.get()), (1, 0));
    // The content stopped without a tick of its own (a key that ended the motion).
    pacer.follow(false, || panic!("not asked"));
    pacer.follow(false, || panic!("not asked"));
    assert_eq!((clock.0.acquired.get(), clock.0.released.get()), (1, 1));
    assert!(!pacer.is_held());
    // And a new run takes it again.
    pacer.follow(true, || (1.0, 0));
    assert_eq!(clock.0.acquired.get(), 2);
}

#[test]
fn the_last_tick_always_draws_and_gives_the_clock_back() {
    let (mut pacer, clock) = started(0.5, 240);
    // Ticks 1 to 12 at half of 240 Hz: the first tick of a run, every second one after it, and the last.
    let drawn = run(&mut pacer, 12, |_| true);
    assert_eq!(drawn, [1, 3, 5, 7, 9, 11, 12]);
    assert_eq!(clock.0.released.get(), 1, "parked with the last tick");
    assert!(!pacer.is_held());
}

#[test]
fn a_run_that_ends_on_a_tick_the_limit_would_skip_still_draws_it() {
    let (mut pacer, _) = started(0.5, 240);
    // Ten ticks: the tenth is not one the half rate draws, and it ends the run.
    assert_eq!(run(&mut pacer, 10, |_| true), [1, 3, 5, 7, 9, 10]);
}

#[test]
fn the_pace_follows_the_ratio_of_the_monitor() {
    for (ratio, expected) in [(1.0_f32, 12), (0.5, 7), (0.25, 4)] {
        let (mut pacer, _) = started(ratio, 240);
        let drawn = run(&mut pacer, 12, |_| true);
        assert_eq!(drawn.len(), expected, "ratio {ratio}: {drawn:?}");
        assert_eq!(drawn.first(), Some(&1));
        assert_eq!(drawn.last(), Some(&12));
    }
    // No refresh rate known: no limit, every tick draws.
    let (mut pacer, _) = started(0.25, 0);
    assert_eq!(run(&mut pacer, 8, |_| true).len(), 8);
}

#[test]
fn a_redraw_asked_for_on_a_skipped_tick_is_drawn_on_the_next_one_that_draws() {
    let (mut pacer, _) = started(0.5, 240);
    // Tick 2 asks for a redraw and is skipped; tick 3 asks for nothing but is the next frame and draws what was owed.
    assert_eq!(run(&mut pacer, 6, |i| i == 2), [3]);
    // A tick that asks for nothing and owes nothing draws nothing, due or not.
    let (mut pacer, _) = started(1.0, 240);
    assert_eq!(run(&mut pacer, 6, |i| i == 4), [4]);
}

#[test]
fn a_redraw_still_owed_when_the_run_ends_without_a_tick_is_given_back_once() {
    let (mut pacer, clock) = started(0.5, 240);
    // Tick 1 draws; tick 2 asks for a redraw and is skipped by the limit: it is owed.
    assert!(pacer.settle(PERIOD, PERIOD, true, true));
    assert!(!pacer.settle(2 * PERIOD, PERIOD, true, true));
    // A key ends the motion before tick 3: the host is told to draw what was owed.
    assert!(pacer.follow(false, || panic!("not asked")));
    assert_eq!(clock.0.released.get(), 1);
    // Once: nothing is owed after that, and a run that owes nothing says no.
    assert!(!pacer.follow(false, || panic!("not asked")));
    let (mut pacer, _) = started(1.0, 240);
    assert!(pacer.settle(PERIOD, PERIOD, true, true));
    assert!(!pacer.follow(false, || panic!("not asked")));
}

#[test]
fn a_content_that_animates_without_a_clock_is_told_to_finish() {
    assert!(finishes_now(true, false));
    assert!(!finishes_now(true, true));
    assert!(!finishes_now(false, false));
    assert!(!finishes_now(false, true));
    assert_eq!(FINISH_NOW, i64::MAX);
}

#[test]
fn a_stale_frame_is_the_clocks_to_skip() {
    let clock = Fake::default();
    let pacer = Pacer::new(clock.clone());
    assert!(pacer.ack(LPARAM(0)));
    clock.0.stale.set(true);
    assert!(!pacer.ack(LPARAM(0)));
}

#[test]
fn the_limit_is_the_ratio_of_the_monitor_on_its_refresh_rate() {
    let mut ratio = FpsRatio::default();
    ratio.set(D1, 0.75);
    assert_eq!(rate_of(&ratio, Some(D1), 240), (0.75, 240));
    // Another monitor, and a window on none, take the default (half).
    assert_eq!(rate_of(&ratio, Some(D2), 240), (0.5, 240));
    assert_eq!(rate_of(&ratio, None, 240), (0.5, 240));
    // The floor of 60 frames a second: half of 60 Hz is the whole of it.
    assert_eq!(rate_of(&ratio, Some(D2), 60), (1.0, 60));
    // A monitor that says nothing gets no limit.
    assert_eq!(rate_of(&ratio, Some(D1), 0), (1.0, 0));
}

#[test]
fn the_ratio_the_app_set_is_the_one_a_motion_reads() {
    assert_eq!(current_rate(Some(D1), 240), (0.5, 240));
    let mut ratio = FpsRatio::default();
    ratio.set(D1, 0.25);
    crate::popup::set_fps_ratio(ratio);
    assert_eq!(current_rate(Some(D1), 240), (0.25, 240));
    assert_eq!(current_rate(Some(D2), 240), (0.5, 240));
}
