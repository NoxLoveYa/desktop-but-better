use super::*;

const MS: i64 = 10_000;

/// Compositor tick times of a fake clock: `n` ticks `period` apart from `start`, each moved by
/// `jitter(i)`.
fn ticks(n: usize, start: i64, period: i64, jitter: impl Fn(usize) -> i64) -> Vec<i64> {
    (0..n)
        .map(|i| start + i as i64 * period + jitter(i))
        .collect()
}

#[test]
fn the_period_is_nominal_until_it_is_measured() {
    let mut e = PeriodEstimator::new();
    assert_eq!(e.period(), NOMINAL_PERIOD);
    for t in ticks(MIN_SAMPLES, 1_000, 40_000, |_| 0) {
        e.tick(t);
    }
    // MIN_SAMPLES ticks make MIN_SAMPLES - 1 intervals.
    assert_eq!(e.period(), NOMINAL_PERIOD);
    e.tick(1_000 + MIN_SAMPLES as i64 * 40_000);
    assert_eq!(e.period(), 40_000);
}

#[test]
fn the_period_follows_the_ticks_not_the_refresh_rate() {
    // DWM composed 270 frames a second: 37 037 in 100 ns.
    let mut e = PeriodEstimator::new();
    let mut at = 0i64;
    for i in 0..100 {
        at += 37_037 + (i % 3 - 1) * 50;
        e.tick(at);
    }
    let p = e.period();
    assert!((37_000..=37_100).contains(&p), "{p}");
}

#[test]
fn a_missed_tick_or_a_stall_does_not_move_the_median() {
    let mut e = PeriodEstimator::new();
    let mut at = 0i64;
    for i in 0..40 {
        // Every 8th tick is missed (twice the interval); once the clock stalls for 300 ms.
        at += if i % 8 == 7 { 2 * 60_000 } else { 60_000 };
        if i == 20 {
            at += 3_000_000;
        }
        e.tick(at);
    }
    assert_eq!(e.period(), 60_000);
}

#[test]
fn a_park_does_not_count_as_an_interval_and_keeps_the_period() {
    let mut e = PeriodEstimator::new();
    for t in ticks(20, 0, 60_000, |_| 0) {
        e.tick(t);
    }
    e.interrupted();
    // Resumes after a short park (under the 100 ms gap limit, which would otherwise count).
    e.tick(1_200_000 + 500_000);
    assert_eq!(e.period(), 60_000);
    e.tick(1_200_000 + 500_000 + 60_000);
    assert_eq!(e.period(), 60_000);
}

#[test]
fn the_estimator_adapts_to_a_new_display_rate() {
    let mut e = PeriodEstimator::new();
    let mut at = 0i64;
    for _ in 0..40 {
        at += 60_000;
        e.tick(at);
    }
    for _ in 0..40 {
        at += 166_000;
        e.tick(at);
    }
    assert_eq!(e.period(), 166_000);
}

#[test]
fn the_pacer_marks_timeouts_and_does_not_learn_from_them() {
    let mut p = Pacer::new();
    let mut at = 0i64;
    for _ in 0..10 {
        at += 60_000;
        let f = p.on_wake(at, true);
        assert!(!f.from_timeout);
        assert_eq!(f.target, at);
    }
    assert_eq!(p.period(), 60_000);
    // Ten timeouts, 8 ms apart: the period stays.
    for _ in 0..10 {
        at += 8 * MS;
        let f = p.on_wake(at, false);
        assert!(f.from_timeout);
        assert_eq!(f.period, 60_000);
    }
    p.parked();
    assert_eq!(p.period(), 60_000);
}

#[test]
fn a_frame_survives_the_message() {
    for frame in [
        Frame {
            target: 123_456_789_012,
            period: 37_037,
            from_timeout: false,
        },
        Frame {
            target: 1,
            period: 166_667,
            from_timeout: true,
        },
        Frame {
            target: i64::from(u32::MAX) * 3,
            period: 0,
            from_timeout: false,
        },
    ] {
        let (w, l) = frame.to_message();
        assert_eq!(Frame::from_message(w, l), frame);
    }
}

#[test]
fn the_generation_travels_next_to_the_frame() {
    let frame = Frame {
        target: 99,
        period: i64::from(i32::MAX),
        from_timeout: true,
    };
    for generation in [0, 1, 0x7FFF_FFFF, u32::MAX] {
        let (w, l) = frame.to_message_generation(generation);
        assert_eq!(Frame::from_message(w, l), frame);
        assert_eq!(Frame::generation(l), generation);
    }
    assert_eq!(Frame::generation(frame.to_message().1), 0);
}

#[test]
fn only_the_latest_frame_releases_the_clock() {
    let s = Shared::default();
    assert!(!s.pending());
    let (g1, was) = s.begin_post();
    assert!((g1, was, s.pending()) == (1, false, true));
    // The UI thread is blocked; the clock posts again after the timeout.
    let (g2, was) = s.begin_post();
    assert!(
        (g2, was) == (2, true),
        "the first frame was still in flight"
    );
    // The old frame is handled late: it neither releases the clock nor draws.
    assert!(!s.ack(g1));
    assert!(
        s.pending(),
        "the newer frame is still queued: the next tick must not post a third"
    );
    assert_eq!(ack_state(s.pending(), 10, 10), AckState::Waiting);
    // The newer one does.
    assert!(s.ack(g2));
    assert!(!s.pending());
    // A second acknowledgement of the same frame changes nothing.
    let (g3, was) = s.begin_post();
    assert!((g3, was) == (3, false));
    assert!(!s.ack(g2) && s.pending());
}

#[test]
fn an_acknowledgement_between_the_check_and_the_post_is_not_a_resend() {
    let s = Shared::default();
    let (g1, _) = s.begin_post();
    // The tick saw the frame overdue; the handler acknowledged it before the clock posted.
    assert!(s.ack(g1));
    let (_, was_pending) = s.begin_post();
    assert!(
        !was_pending,
        "nothing was in flight any more: not counted as a resend"
    );
}

#[test]
fn a_post_that_failed_is_given_back() {
    let s = Shared::default();
    let (g, _) = s.begin_post();
    // The clock thread acknowledges the frame nobody will receive.
    assert!(s.ack(g));
    assert!(!s.pending());
    s.begin_post();
    s.clear_pending();
    assert!(!s.pending(), "a parked clock has nothing in flight");
}

#[test]
fn the_post_delay_is_clamped_below_half_a_frame() {
    assert_eq!(post_delay_100ns(0.0, 40_000), 0);
    assert_eq!(post_delay_100ns(0.25, 40_000), 10_000);
    assert_eq!(post_delay_100ns(0.5, 40_000), 10_000);
    assert_eq!(post_delay_100ns(-1.0, 40_000), 0);
    assert_eq!(post_delay_100ns(f64::NAN, 40_000), 0);
    assert_eq!(FrameClockOptions::default().post_delay_frames, 0.0);
}

#[test]
fn a_frame_that_is_never_acknowledged_is_given_up_after_the_timeout() {
    let posted = 1_000_000;
    // Nothing in flight: free, whatever the times.
    assert_eq!(
        ack_state(false, posted + 10 * ACK_TIMEOUT, posted),
        AckState::Free
    );
    // In flight: skipped until the timeout, then the next tick posts again.
    assert_eq!(ack_state(true, posted, posted), AckState::Waiting);
    assert_eq!(
        ack_state(true, posted + ACK_TIMEOUT - 1, posted),
        AckState::Waiting
    );
    assert_eq!(
        ack_state(true, posted + ACK_TIMEOUT, posted),
        AckState::Overdue
    );
}

// A slow but working UI thread (a few frames late) is not disturbed.
const _: () = assert!(ACK_TIMEOUT > 10 * NOMINAL_PERIOD);

#[test]
fn the_clock_runs_exactly_while_animations_hold_it() {
    let c = RunCount::default();
    assert!(!c.is_running());
    // The first acquire starts it, the others do not.
    assert!(c.acquire());
    assert!(!c.acquire());
    assert!(c.is_running());
    assert_eq!(c.get(), 2);
    // Only the last release parks it.
    assert!(!c.release());
    assert!(c.is_running());
    assert!(c.release());
    assert!(!c.is_running());
    // An unmatched release changes nothing, and the next acquire starts it again.
    assert!(!c.release());
    assert_eq!(c.get(), 0);
    assert!(c.acquire());
}
