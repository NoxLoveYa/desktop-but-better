//! The scheme hold (docs/start-launcher.md 8.2.2 rule 3): which luma reads may start.

use super::*;
use crate::glass_window::refraction::scheme::may_measure;

/// A refraction state that is live (the first frame is in) with an automatic scheme.
fn live() -> Refraction {
    let t0 = Instant::now();
    let mut r = Refraction::default();
    let on = Inputs {
        setting: true,
        has_glass: true,
        env_ok: true,
        fullscreen: false,
        ready: true,
    };
    r.machine.set_inputs(on, t0);
    r.machine.first_frame();
    assert!(r.live());
    r
}

#[test]
fn a_read_may_start_when_the_scheme_is_automatic_and_live_unless_held_and_already_measured() {
    for bits in 0..16u8 {
        let (auto, live, held, measured) =
            (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
        let expected = auto && live && !(held && measured);
        assert_eq!(
            may_measure(auto, live, held, measured),
            expected,
            "auto {auto}, live {live}, held {held}, measured {measured}"
        );
    }
}

#[test]
fn the_hand_overs_first_read_still_happens_with_the_hold_on() {
    let mut r = live();
    r.set_scheme_held(true);
    assert!(
        r.may_measure(true),
        "held before the first read: the hand-over waits on it"
    );
    r.note_measured();
    assert!(!r.may_measure(true), "held and measured: no more reads");
    assert!(
        !r.may_measure(true),
        "and it stays so, whatever the backdrop does"
    );
}

#[test]
fn without_the_hold_every_read_may_start() {
    let mut r = live();
    r.note_measured();
    assert!(r.may_measure(true));
    r.set_scheme_held(true);
    assert!(!r.may_measure(true));
    r.set_scheme_held(false);
    assert!(
        r.may_measure(true),
        "the hold ended: the scheme follows again"
    );
}

#[test]
fn a_fixed_scheme_never_measures() {
    let mut r = live();
    r.set_scheme_held(true);
    assert!(!r.may_measure(false));
    r.set_scheme_held(false);
    assert!(!r.may_measure(false));
}

#[test]
fn option_b_never_measures() {
    let mut r = Refraction::default();
    assert!(!r.live());
    assert!(!r.may_measure(true));
    r.set_scheme_held(true);
    assert!(!r.may_measure(true));
}

#[test]
fn leaving_live_gives_the_next_live_period_its_first_read_again() {
    let mut r = live();
    r.set_scheme_held(true);
    r.note_measured();
    assert!(!r.may_measure(true));
    // Paused, suspended, failed or back to option B: the window calls `left_live`.
    r.left_live();
    assert!(
        r.may_measure(true),
        "the next hand-over reads once more, with the hold still on"
    );
    r.note_measured();
    assert!(!r.may_measure(true));
}

#[test]
fn a_new_window_has_no_hold() {
    let r = Refraction::default();
    assert!(!r.scheme_held, "a parked popup window carries no hold");
    assert!(!r.measured_since_live);
}
