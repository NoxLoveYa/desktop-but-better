//! The landing-latency estimate: what the probe ([`super::probe`]) measures, one number per mirror.
//!
//! Every animation tick gives a sample (compositor tick to the mirror frame the update landed in, in
//! 100 ns). The samples of one animation burst are kept in a fixed array; when the burst is over
//! ([`LatencyEstimate::end_burst`]) their median is folded into an exponentially weighted average, the
//! step clamped, so one bad burst (a game load spike) moves the estimate by at most a frame. The
//! estimate never changes during a burst: a lead that jumps mid-animation moves the pose by a frame,
//! and that shows.
//!
//! The estimate is in time (100 ns), not in frames, so it does not depend on the frame length (VRR, a
//! refresh change); the range check and the step clamp take the frame length of the call. Nothing in
//! this file calls Windows.

/// The most samples one burst keeps (the rest are dropped: the median of 32 is as good as any).
pub const BURST_CAPACITY: usize = 32;

/// How the estimate follows the samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LatencyConfig {
    /// Weight of a burst's median in the average (0..=1).
    pub alpha: f64,
    /// A burst with fewer samples changes nothing.
    pub min_samples: usize,
    /// A sample outside `[lo, hi]` compositor frames is rejected.
    pub range_frames: (f64, f64),
    /// One burst moves the estimate by at most this many frames.
    pub max_step_frames: f64,
}

impl Default for LatencyConfig {
    fn default() -> Self {
        Self {
            alpha: 0.5,
            min_samples: 3,
            range_frames: (0.25, 6.0),
            max_step_frames: 1.0,
        }
    }
}

/// The estimate of one mirror, and the burst it is collecting.
#[derive(Clone, Debug)]
pub struct LatencyEstimate {
    config: LatencyConfig,
    est: Option<i64>,
    burst: [i64; BURST_CAPACITY],
    n: usize,
    accepted: u64,
    rejected: u64,
}

fn frame_100ns(frame_ms: f64) -> f64 {
    frame_ms * 10_000.0
}

impl LatencyEstimate {
    /// An estimate with no value yet.
    pub fn new(config: LatencyConfig) -> Self {
        Self {
            config,
            est: None,
            burst: [0; BURST_CAPACITY],
            n: 0,
            accepted: 0,
            rejected: 0,
        }
    }

    /// One landing sample (100 ns) of the running burst. False when it was rejected (out of range) or
    /// dropped (the burst is full).
    pub fn sample(&mut self, landing: i64, frame_ms: f64) -> bool {
        let frame = frame_100ns(frame_ms);
        let (lo, hi) = self.config.range_frames;
        if (landing as f64) < lo * frame || (landing as f64) > hi * frame {
            self.rejected += 1;
            return false;
        }
        if self.n == BURST_CAPACITY {
            return false;
        }
        self.burst[self.n] = landing;
        self.n += 1;
        self.accepted += 1;
        true
    }

    /// The burst is over: its median is folded in when it had enough samples, and the burst is cleared.
    /// The first median becomes the estimate; later ones move it by `alpha` of the difference, at most
    /// `max_step_frames`.
    pub fn end_burst(&mut self, frame_ms: f64) {
        let n = std::mem::take(&mut self.n);
        if n == 0 || n < self.config.min_samples {
            return;
        }
        let samples = &mut self.burst[..n];
        samples.sort_unstable();
        let median = if n % 2 == 1 {
            samples[n / 2]
        } else {
            (samples[n / 2 - 1] + samples[n / 2]) / 2
        };
        self.est = Some(match self.est {
            None => median,
            Some(est) => {
                let max = (self.config.max_step_frames * frame_100ns(frame_ms)).round();
                let step = (self.config.alpha * (median - est) as f64).clamp(-max, max);
                est + step.round() as i64
            }
        });
    }

    /// The estimate in 100 ns, once a burst has given one.
    pub fn current(&self) -> Option<i64> {
        self.est
    }

    /// Samples taken into a burst so far.
    pub fn accepted(&self) -> u64 {
        self.accepted
    }

    /// Samples rejected as out of range so far.
    pub fn rejected(&self) -> u64 {
        self.rejected
    }

    /// Samples of the running burst.
    pub fn burst_len(&self) -> usize {
        self.n
    }
}

#[cfg(test)]
mod tests {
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
}
