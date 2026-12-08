//! The dock's frame skip (`View::on_frame`) against its slide between monitors. The view needs a window, so this runs the
//! same steps on the same pieces: animator, then limit, then (on a drawn tick only) the phase step of `View::step_slide`.

use std::cell::Cell;

use windows::Win32::Foundation::LPARAM;

use super::*;
use crate::anim::{Anim, AnimId, Animator, ClockControl};

const SLIDE: AnimId = AnimId(1);
const BOUNCE: AnimId = AnimId(2);
const P279: i64 = 35_842;

#[derive(Default)]
pub(super) struct Clock(pub(super) Cell<i32>);

impl ClockControl for &Clock {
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

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Out,
    In,
}

/// What `View` keeps of a slide.
struct Dock<'a> {
    animator: Animator<&'a Clock>,
    limit: FrameLimit,
    slide: Option<Phase>,
    slide_f: f32,
    /// The phase the slide was in at each drawn tick.
    phases_drawn: Vec<Phase>,
}

impl Dock<'_> {
    /// `View::step_slide` without the window.
    fn step_slide(&mut self) {
        while let Some(phase) = self.slide {
            if let Some(v) = self.animator.value(SLIDE) {
                self.slide_f = v;
            }
            if self.animator.is_running(SLIDE) {
                return;
            }
            match phase {
                Phase::Out => {
                    self.slide = Some(Phase::In);
                    self.slide_f = 1.0;
                    self.animator.start(SLIDE, Anim::slide(1.0, 0.0));
                }
                Phase::In => {
                    self.slide = None;
                    self.slide_f = 0.0;
                    self.animator.cancel(SLIDE);
                    return;
                }
            }
        }
    }

    /// `View::on_frame`: returns whether the tick drew.
    fn on_frame(&mut self, now: i64) -> bool {
        let running = self.animator.on_frame(now);
        if !self.limit.should_draw(now, P279, running) {
            return false;
        }
        self.step_slide();
        if let Some(p) = self.slide {
            self.phases_drawn.push(p);
        }
        true
    }
}

/// A slide that starts with a bounce running (or not), at `ratio` of 279 Hz. The bounce is cancelled `bounce_for` ticks
/// in (an app that finished starting, outside any frame). Returns the dock, the ticks that drew and the ticks run.
fn run(
    ratio: f32,
    bounce: bool,
    bounce_for: usize,
    clock: &Clock,
) -> (Dock<'_>, Vec<usize>, usize) {
    let mut dock = Dock {
        animator: Animator::new(clock),
        limit: FrameLimit::default(),
        slide: Some(Phase::Out),
        slide_f: 0.0,
        phases_drawn: Vec::new(),
    };
    dock.limit.set(ratio, 279);
    if bounce {
        dock.animator.start(BOUNCE, Anim::bounce());
    }
    dock.animator.start(SLIDE, Anim::slide(0.0, 1.0));
    let (mut drawn, mut n) = (Vec::new(), 0);
    while dock.animator.is_animating() {
        if bounce && n == bounce_for {
            dock.animator.cancel(BOUNCE);
            if !dock.animator.is_animating() {
                // Nothing runs: no tick comes (the clock parked); the caller of the cancel draws.
                break;
            }
        }
        let now = (n as f64 * UNITS_PER_SECOND / 279.0).round() as i64;
        if dock.on_frame(now) {
            drawn.push(n);
        }
        n += 1;
        assert!(n < 2000, "the animation never ends");
    }
    (dock, drawn, n)
}

#[test]
fn a_slide_at_a_quarter_while_a_bounce_runs_reaches_in_and_ends_on_a_drawn_frame() {
    let clock = Clock::default();
    // 200 ms is 56 ticks: Out ends near tick 56 (the bounce keeps the run going, so a skipped tick may be the one), In
    // runs to about tick 116. The app stops bouncing at tick 80, in the middle of In: the slide ends the run.
    let (dock, drawn, n) = run(0.25, true, 80, &clock);
    assert!(
        dock.phases_drawn.contains(&Phase::In),
        "{:?}",
        dock.phases_drawn
    );
    assert_eq!((dock.slide, dock.slide_f), (None, 0.0));
    assert_eq!(*drawn.last().unwrap(), n - 1, "the last tick drew");
    assert!(drawn.len() * 3 < n, "{} of {n} ticks drew", drawn.len());
    assert_eq!(clock.0.get(), 0, "the clock is given back");
}

#[test]
fn a_slide_that_ends_while_the_bounce_goes_on_is_finished_by_a_later_drawn_tick() {
    let clock = Clock::default();
    // The bounce outlasts the slide: its end falls on a tick that is not due, and the next drawn tick steps it. The
    // slide is done long before the bounce stops (tick 400).
    let (dock, drawn, n) = run(0.25, true, 400, &clock);
    assert_eq!((dock.slide, dock.slide_f), (None, 0.0));
    assert_eq!(n, 400, "the bounce was still going when the slide was over");
    assert!(drawn.len() < n / 3);
}

#[test]
fn a_slide_alone_at_a_quarter_ends_on_a_drawn_frame_too() {
    let clock = Clock::default();
    let (dock, drawn, n) = run(0.25, false, 0, &clock);
    assert_eq!((dock.slide, dock.slide_f), (None, 0.0));
    assert_eq!(*drawn.last().unwrap(), n - 1);
    assert!(dock.phases_drawn.contains(&Phase::In));
}
