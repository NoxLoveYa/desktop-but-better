//! The dock's frame skip against its slide between monitors. The animator, the limit and `draws` are the real ones; the
//! mock keeps what `View` keeps of a slide and runs the same phase step as `View::step_slide` (the view needs a window).

use super::*;
use crate::anim::{Anim, AnimId, Animator};

const SLIDE: AnimId = AnimId(1);
const BOUNCE: AnimId = AnimId(2);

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
    /// Whether `draws` is asked with the phases (`View::phases`), or with none (the rule before the phase check).
    phase_check: bool,
}

impl Dock<'_> {
    /// `View::phases`.
    fn phases(&self) -> Phases {
        Phases {
            slide: self.slide.is_some(),
            slide_running: self.animator.is_running(SLIDE),
            ..Phases::default()
        }
    }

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
        let phases = if self.phase_check {
            self.phases()
        } else {
            Phases::default()
        };
        if !draws(&mut self.limit, now, P279, running, phases) {
            return false;
        }
        self.step_slide();
        if let Some(p) = self.slide {
            self.phases_drawn.push(p);
        }
        true
    }
}

fn dock(clock: &Clock, ratio: f32, phase_check: bool) -> Dock<'_> {
    Dock {
        animator: Animator::new(clock),
        limit: limited(ratio, 279),
        slide: None,
        slide_f: 0.0,
        phases_drawn: Vec::new(),
        phase_check,
    }
}

impl Dock<'_> {
    fn start_slide(&mut self) {
        self.slide = Some(Phase::Out);
        self.animator.start(SLIDE, Anim::slide(0.0, 1.0));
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
    let mut dock = dock(clock, ratio, true);
    if bounce {
        dock.animator.start(BOUNCE, Anim::bounce());
    }
    dock.start_slide();
    let (mut drawn, mut n) = (Vec::new(), 0);
    while dock.animator.is_animating() {
        if bounce && n == bounce_for {
            dock.animator.cancel(BOUNCE);
            if !dock.animator.is_animating() {
                // Nothing runs: no tick comes (the clock parked); the caller of the cancel draws.
                break;
            }
        }
        if dock.on_frame(at(n, P279)) {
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
    // 200 ms is 56 ticks: Out ends near tick 56, In runs to about tick 116. The app stops bouncing at tick 80, in the
    // middle of In: the slide ends the run.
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
fn a_slide_that_ends_while_the_bounce_goes_on_is_finished_while_the_bounce_goes_on() {
    let clock = Clock::default();
    // The bounce outlasts the slide (tick 400): the slide is over long before it.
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

/// The tick on which the slide of [`bounce_cancelled_right_after_the_slide_end`] ends its first run: it starts at tick 1
/// (a run is timed from its first frame) and lasts 200 ms, 56 ticks of 279 Hz.
const SLIDE_ENDS: usize = 57;

/// A bounce runs from tick 0, the slide starts at tick 1 and its run ends at tick [`SLIDE_ENDS`], a tick that the plan of
/// a quarter (0, 4, 8, ...) skips. The app finishes starting right after that tick, outside any frame: the animator is
/// idle and the clock parks. Returns the dock after the run.
fn bounce_cancelled_right_after_the_slide_end(clock: &Clock, phase_check: bool) -> Dock<'_> {
    let mut dock = dock(clock, 0.25, phase_check);
    dock.animator.start(BOUNCE, Anim::bounce());
    let mut n = 0;
    while dock.animator.is_animating() {
        if n == 1 {
            dock.start_slide();
        }
        let mut plan = dock.limit;
        dock.on_frame(at(n, P279));
        if n == SLIDE_ENDS {
            assert!(
                !plan.should_draw(at(n, P279), P279, true),
                "the plan alone skips the tick on which the slide's run ends"
            );
            dock.animator.cancel(BOUNCE);
        }
        n += 1;
        assert!(n < 2000, "the animation never ends");
    }
    dock
}

#[test]
fn a_slide_whose_end_falls_on_a_skipped_tick_is_still_finished_when_the_bounce_is_cancelled() {
    // Before the phase check this left the slide at `Out` for good: the tick that ended the run was skipped, then the only
    // other animation was cancelled, the clock parked, and nothing stepped the phase again.
    let clock = Clock::default();
    let dock = bounce_cancelled_right_after_the_slide_end(&clock, true);
    assert_eq!((dock.slide, dock.slide_f), (None, 0.0));
    assert!(dock.phases_drawn.contains(&Phase::In));
    assert_eq!(clock.0.get(), 0, "the clock is given back");
}

#[test]
fn the_same_run_without_the_phase_check_leaves_the_slide_stuck() {
    // The rule as it was: the proof that the test above can fail.
    let clock = Clock::default();
    let dock = bounce_cancelled_right_after_the_slide_end(&clock, false);
    assert_eq!(dock.slide, Some(Phase::Out), "stuck below the old monitor");
}
