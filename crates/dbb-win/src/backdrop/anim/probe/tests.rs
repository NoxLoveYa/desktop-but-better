use super::*;

const MS: i64 = 10_000;

#[test]
fn a_disarmed_probe_ignores_frames() {
    let p = LandingProbe::default();
    p.on_frame(100 * MS, 0);
    p.on_frame(101 * MS, 3);
    assert_eq!(p.take(), None);
    assert!(!p.is_armed());
}

#[test]
fn a_frame_older_than_the_post_is_ignored() {
    let p = LandingProbe::default();
    p.arm(100 * MS, 104 * MS);
    p.on_frame(103 * MS, 0);
    assert!(p.is_armed());
    assert_eq!(p.take(), None);
    // Even with skipped frames before it: they are older still.
    p.on_frame(102 * MS, 2);
    assert!(p.is_armed());
}

#[test]
fn the_first_frame_after_the_post_is_the_landing_and_disarms() {
    let p = LandingProbe::default();
    p.arm(100 * MS, 104 * MS);
    p.on_frame(104 * MS, 0);
    assert!(!p.is_armed());
    // A later frame does not change the sample.
    p.on_frame(109 * MS, 0);
    assert_eq!(p.take(), Some(4 * MS));
    assert_eq!(p.take(), None, "a sample is taken once");
}

#[test]
fn skipped_frames_before_the_landing_disarm_without_a_sample() {
    let p = LandingProbe::default();
    p.arm(100 * MS, 104 * MS);
    p.on_frame(110 * MS, 1);
    assert!(!p.is_armed());
    assert_eq!(p.take(), None);
    // Nothing follows until the next arm.
    p.on_frame(115 * MS, 0);
    assert_eq!(p.take(), None);
}

#[test]
fn a_new_arm_replaces_an_unused_one() {
    let p = LandingProbe::default();
    p.arm(100 * MS, 104 * MS);
    p.arm(120 * MS, 124 * MS);
    p.on_frame(125 * MS, 0);
    assert_eq!(p.take(), Some(5 * MS), "counted from the second tick");
}

#[test]
fn a_new_arm_forgets_the_sample_of_the_old_one() {
    let p = LandingProbe::default();
    p.arm(100 * MS, 104 * MS);
    p.on_frame(105 * MS, 0);
    // The sample waits to be taken; the tracker arms again first (a tick that took none).
    p.arm(120 * MS, 124 * MS);
    assert!(p.is_armed());
    assert_eq!(p.take(), None, "the old landing is not the new arm's");
    p.on_frame(127 * MS, 0);
    assert_eq!(p.take(), Some(7 * MS));
}

#[test]
fn clear_forgets_the_arm_and_the_sample() {
    let p = LandingProbe::default();
    p.arm(100 * MS, 104 * MS);
    p.on_frame(105 * MS, 0);
    p.arm(120 * MS, 124 * MS);
    p.clear();
    assert!(!p.is_armed());
    assert_eq!(p.take(), None);
}

#[test]
fn the_trace_is_off_until_asked_for_and_drains_once() {
    let p = LandingProbe::default();
    assert!(!p.tracing());
    p.set_trace(true);
    p.record(LandingRecord {
        tick_at: 1,
        posted_at: 2,
        landing: Some(3),
    });
    assert_eq!(p.drain_trace().len(), 1);
    assert!(p.drain_trace().is_empty());
    p.set_trace(false);
    assert!(!p.tracing());
}
