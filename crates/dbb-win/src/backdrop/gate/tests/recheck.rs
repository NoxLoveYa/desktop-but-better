//! The kept frame of a quiet spell and the interval that drops frames unchecked: pure bookkeeping.

use super::*;

#[test]
fn a_frame_inside_the_recheck_interval_after_a_quiet_check_is_not_checked() {
    const MS: i64 = 10_000;
    let r = region();
    let quiet = Some((1_000 * MS, r));
    let skips = |now_ms: i64| skips_probe(quiet, now_ms * MS, r, false, false, 100 * MS);
    assert!(skips(1_000), "the same instant");
    assert!(skips(1_001));
    assert!(skips(1_099), "99 ms after");
    assert!(!skips(1_100), "100 ms after: checked again");
    assert!(!skips(5_000), "long after");
    assert!(!skips(999), "the clock went backwards: checked");
    assert!(
        !skips_probe(None, 1_001 * MS, r, false, false, 100 * MS),
        "no quiet check yet"
    );
}

#[test]
fn the_recheck_never_delays_a_first_frame_a_new_region_a_tap_or_a_zero_interval() {
    const MS: i64 = 10_000;
    let r = region();
    let quiet = Some((1_000 * MS, r));
    let now = 1_010 * MS;
    assert!(skips_probe(quiet, now, r, false, false, 100 * MS));
    assert!(
        !skips_probe(quiet, now, r, true, false, 100 * MS),
        "the first frame after a start or a resume"
    );
    assert!(
        !skips_probe(quiet, now, r, false, true, 100 * MS),
        "a tap wants every frame"
    );
    assert!(
        !skips_probe(quiet, now, Region { x: 9, ..r }, false, false, 100 * MS),
        "a region change"
    );
    assert!(
        !skips_probe(quiet, now, r, false, false, 0),
        "interval 0: every frame is checked"
    );
    assert!(!skips_probe(quiet, now, r, false, false, -5));
}

const MS: i64 = 10_000;

#[test]
fn a_skipped_frame_with_no_successor_is_checked_at_the_deadline() {
    let mut r = Recheck::default();
    // Skipped at 1_040 ms, the quiet spell ends at 1_100 ms: the timer is armed for the 60 ms left.
    assert_eq!(r.on_skip("a", 1_100 * MS, 1_040 * MS), Some(60 * MS));
    assert!(r.is_held());
    assert_eq!(r.on_deadline(1_100 * MS), Due::Check("a"));
    assert!(!r.is_held());
    assert_eq!(
        r.on_deadline(1_101 * MS),
        Due::Nothing,
        "a frame is checked once"
    );
}

#[test]
fn the_newest_skipped_frame_is_the_one_kept_and_the_timer_is_armed_once() {
    let mut r = Recheck::default();
    assert_eq!(r.on_skip("a", 1_100 * MS, 1_010 * MS), Some(90 * MS));
    assert_eq!(
        r.on_skip("b", 1_100 * MS, 1_050 * MS),
        None,
        "already armed"
    );
    assert_eq!(r.on_skip("c", 1_100 * MS, 1_090 * MS), None);
    assert_eq!(r.on_deadline(1_100 * MS + 5), Due::Check("c"));
}

#[test]
fn a_frame_checked_on_its_own_drops_the_kept_one_and_disarms() {
    let mut r = Recheck::default();
    assert_eq!(r.on_skip("a", 1_100 * MS, 1_010 * MS), Some(90 * MS));
    assert!(r.on_frame(), "a timer was armed: disarm it");
    assert!(!r.is_held());
    assert_eq!(
        r.on_deadline(1_100 * MS),
        Due::Nothing,
        "the callback that was on its way finds nothing"
    );
    assert!(!r.on_frame(), "nothing armed, nothing to disarm");
    // The next skip arms again.
    assert_eq!(r.on_skip("b", 1_300 * MS, 1_200 * MS), Some(100 * MS));
}

#[test]
fn an_early_or_stale_callback_waits_for_the_kept_frame_and_never_loses_it() {
    let mut r = Recheck::default();
    assert_eq!(r.on_skip("a", 1_100 * MS, 1_010 * MS), Some(90 * MS));
    assert_eq!(r.on_deadline(1_099 * MS), Due::Wait(MS), "early");
    assert!(r.is_held());
    // A stale callback of an earlier spell meets a frame of a later one.
    r.on_frame();
    assert_eq!(r.on_skip("b", 1_500 * MS, 1_450 * MS), Some(50 * MS));
    assert_eq!(r.on_deadline(1_110 * MS), Due::Wait(390 * MS));
    assert_eq!(r.on_deadline(1_500 * MS), Due::Check("b"));
}

#[test]
fn a_quiet_spell_with_no_frame_ends_with_elapsed_and_is_armed_once() {
    let mut r: Recheck<&str> = Recheck::default();
    assert_eq!(r.on_quiet(1_100 * MS, 1_000 * MS), Some(100 * MS));
    assert_eq!(r.on_quiet(1_100 * MS, 1_010 * MS), None, "already armed");
    assert_eq!(r.on_deadline(1_050 * MS), Due::Wait(50 * MS), "early");
    assert_eq!(r.on_deadline(1_100 * MS), Due::Elapsed);
    assert_eq!(r.on_deadline(1_101 * MS), Due::Nothing, "once");
    // A frame checked on its own ends the spell: the callback on its way finds nothing.
    assert_eq!(r.on_quiet(1_300 * MS, 1_200 * MS), Some(100 * MS));
    assert!(r.on_frame());
    assert_eq!(r.on_deadline(1_300 * MS), Due::Nothing);
}

#[test]
fn a_frame_kept_in_a_quiet_spell_is_checked_at_its_end() {
    let mut r = Recheck::default();
    assert_eq!(r.on_quiet(1_100 * MS, 1_000 * MS), Some(100 * MS));
    assert_eq!(
        r.on_skip("a", 1_100 * MS, 1_040 * MS),
        None,
        "armed already"
    );
    assert_eq!(r.on_deadline(1_100 * MS), Due::Check("a"));
    assert_eq!(r.on_deadline(1_101 * MS), Due::Nothing);
}

#[test]
fn a_late_frame_is_checked_at_once() {
    let mut r = Recheck::default();
    // The frame arrives after its own deadline passed (a busy handler): the delay is never zero or negative.
    assert_eq!(r.on_skip("a", 1_100 * MS, 1_200 * MS), Some(1));
    assert_eq!(r.on_deadline(1_200 * MS), Due::Check("a"));
}
