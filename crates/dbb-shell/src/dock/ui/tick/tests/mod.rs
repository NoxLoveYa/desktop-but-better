//! `draws` and `Phases`: the decision of a tick, with the real pieces (animator, limit, the function `View::on_frame`
//! calls). The dock itself needs a window, so the phase steps of the slide are the only part the tests stand in for.

use std::cell::Cell;

use windows::Win32::Foundation::LPARAM;

use super::*;
use crate::anim::ClockControl;

mod magnify;
mod slide;

/// The tick period of the owner's 279 Hz display (100 ns).
const P279: i64 = 35_842;

/// The time of tick `n` of a `period` clock (100 ns).
fn at(n: usize, period: i64) -> i64 {
    n as i64 * period
}

/// A frame clock that counts its holds.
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

/// `ratio` of a display that reports `hz`.
fn limited(ratio: f32, hz: u32) -> FrameLimit {
    let mut l = FrameLimit::default();
    l.set(ratio, hz);
    l
}

#[test]
fn a_phase_is_due_when_a_slide_is_on_and_its_run_is_over() {
    let none = Phases::default();
    assert!(!none.due());
    let running = Phases {
        slide: true,
        slide_running: true,
        hide: true,
        hide_running: true,
    };
    assert!(!running.due(), "both runs go on");
    assert!(Phases {
        slide_running: false,
        ..running
    }
    .due());
    assert!(Phases {
        hide_running: false,
        ..running
    }
    .due());
    // No slide, no phase: a run that is not going is nothing to step.
    let rest = Phases {
        slide: false,
        slide_running: false,
        hide: false,
        hide_running: false,
    };
    assert!(!rest.due());
}

#[test]
fn a_due_phase_takes_its_frame_and_the_rhythm_goes_on_from_it() {
    let mut l = limited(0.5, 279);
    let due = Phases {
        slide: true,
        ..Phases::default()
    };
    let drawn: Vec<usize> = (0..8)
        .filter(|&n| {
            let phases = if n == 1 { due } else { Phases::default() };
            draws(&mut l, at(n, P279), P279, true, phases)
        })
        .collect();
    // Tick 1 is not on the plan (0, 2, 4...) but is due; the next frame is a whole interval after it.
    assert_eq!(drawn, [0, 1, 3, 5, 7]);
}

#[test]
fn without_phases_it_is_the_limit() {
    let (mut a, mut b) = (limited(0.5, 279), limited(0.5, 279));
    for n in 0..50 {
        let t = at(n, P279);
        assert_eq!(
            draws(&mut a, t, P279, n < 49, Phases::default()),
            b.should_draw(t, P279, n < 49),
            "tick {n}"
        );
    }
}
