use super::*;

#[test]
fn a_new_tracker_has_no_landing_estimate() {
    let shared = TrackerShared::new(Region {
        x: 0,
        y: 0,
        w: 10,
        h: 10,
    });
    assert_eq!(shared.stats.landing_estimate(), None);
    shared
        .stats
        .landing_est_100ns
        .store(42_000, Ordering::Relaxed);
    assert_eq!(shared.stats.landing_estimate(), Some(42_000));
}

#[test]
fn waiting_for_an_acknowledgement_times_out_and_then_succeeds() {
    let shared = TrackerShared::new(Region {
        x: 0,
        y: 0,
        w: 10,
        h: 10,
    });
    assert!(!shared.wait_ack(1, Duration::from_millis(5)));
    shared.acknowledge();
    assert!(shared.wait_ack(1, Duration::from_millis(5)));
    assert!(!shared.wait_ack(2, Duration::from_millis(5)));
}
