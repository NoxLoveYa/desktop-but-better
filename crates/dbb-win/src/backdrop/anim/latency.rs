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
mod tests;
