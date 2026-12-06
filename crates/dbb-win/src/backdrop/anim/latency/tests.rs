use super::*;

const MS: i64 = 10_000;
const FRAME_MS: f64 = 4.0;

fn estimate() -> LatencyEstimate {
    LatencyEstimate::new(LatencyConfig::default())
}

fn burst(e: &mut LatencyEstimate, landing: i64, count: usize, frame_ms: f64) {
    for _ in 0..count {
        assert!(e.sample(landing, frame_ms));
    }
    e.end_burst(frame_ms);
}

#[test]
fn the_median_of_a_burst_is_the_first_estimate() {
    let mut e = estimate();
    for ms in [10, 90, 8, 9, 11] {
        // 90 ms is out of range (22 frames) and rejected; the rest give a median of 9.5 ms.
        let _ = e.sample(ms * MS, FRAME_MS);
    }
    assert_eq!(e.current(), None, "nothing changes until the burst ends");
    e.end_burst(FRAME_MS);
    assert_eq!(e.current(), Some(95_000));
    assert_eq!((e.accepted(), e.rejected()), (4, 1));
}

#[test]
fn the_estimate_does_not_move_during_a_burst() {
    let mut e = estimate();
    burst(&mut e, 10 * MS, 8, FRAME_MS);
    let before = e.current();
    for _ in 0..20 {
        e.sample(14 * MS, FRAME_MS);
        assert_eq!(e.current(), before);
    }
    e.end_burst(FRAME_MS);
    assert_ne!(e.current(), before);
}

#[test]
fn a_step_of_two_and_a_half_frames_is_followed_within_three_bursts() {
    let mut e = estimate();
    burst(&mut e, 10 * MS, 8, FRAME_MS);
    let target = 10 * MS + (2.5 * FRAME_MS * 10_000.0) as i64;
    let mut errors = Vec::new();
    for _ in 0..3 {
        burst(&mut e, target, 8, FRAME_MS);
        errors.push((target - e.current().unwrap()) as f64 / (FRAME_MS * 10_000.0));
    }
    // First burst: half of 2.5 frames is above the clamp, so one frame; then 0.75, then 0.375.
    assert!((errors[0] - 1.5).abs() < 0.01, "{errors:?}");
    assert!(errors[2] <= 0.5, "{errors:?}");
    // And never more than a frame per burst.
    assert!(
        errors.windows(2).all(|w| w[0] - w[1] <= 1.0 + 1e-9),
        "{errors:?}"
    );
}

#[test]
fn samples_out_of_range_are_rejected_and_counted() {
    let mut e = estimate();
    assert!(
        !e.sample(FRAME_MS as i64 * MS / 5, FRAME_MS),
        "under a quarter of a frame"
    );
    assert!(
        !e.sample((6.5 * FRAME_MS * 10_000.0) as i64, FRAME_MS),
        "over six frames"
    );
    assert!(!e.sample(-5, FRAME_MS));
    assert!(e.sample(2 * MS, FRAME_MS));
    assert_eq!((e.accepted(), e.rejected(), e.burst_len()), (1, 3, 1));
}

#[test]
fn a_burst_with_too_few_samples_changes_nothing() {
    let mut e = estimate();
    burst(&mut e, 10 * MS, 8, FRAME_MS);
    let before = e.current();
    burst(&mut e, 12 * MS, 2, FRAME_MS);
    assert_eq!(e.current(), before);
    assert_eq!(e.burst_len(), 0, "the short burst is gone");
    // Nor does it give a first estimate.
    let mut fresh = estimate();
    burst(&mut fresh, 10 * MS, 2, FRAME_MS);
    assert_eq!(fresh.current(), None);
}

#[test]
fn more_samples_than_the_array_holds_are_dropped() {
    let mut e = estimate();
    for i in 0..BURST_CAPACITY + 10 {
        let stored = e.sample(10 * MS, FRAME_MS);
        assert_eq!(stored, i < BURST_CAPACITY, "sample {i}");
    }
    assert_eq!(
        (e.burst_len(), e.accepted(), e.rejected()),
        (BURST_CAPACITY, BURST_CAPACITY as u64, 0)
    );
    e.end_burst(FRAME_MS);
    assert_eq!(e.current(), Some(10 * MS));
}

#[test]
fn the_same_times_give_the_same_estimate_at_240_and_280_hz() {
    let (mut a, mut b) = (estimate(), estimate());
    let samples = [9 * MS, 10 * MS, 11 * MS, 5_000, 120_000, 100_000];
    for (e, hz) in [(&mut a, 240.0), (&mut b, 280.0)] {
        for _ in 0..3 {
            for s in samples {
                e.sample(s, 1000.0 / hz);
            }
            e.end_burst(1000.0 / hz);
        }
    }
    // 0.5 ms is under a quarter of a frame at both rates and rejected at both.
    assert_eq!(a.current(), b.current());
    assert_eq!(a.rejected(), b.rejected());
}
