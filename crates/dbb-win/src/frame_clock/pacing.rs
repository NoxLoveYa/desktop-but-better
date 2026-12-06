//! The pacing of the clock thread: the frame period from the ticks, the frame to post, the animation count and the
//! acknowledgement state.

use std::sync::atomic::{AtomicU32, Ordering};

use super::{
    Frame, ACK_TIMEOUT, MAX_INTERVAL, MAX_POST_DELAY_FRAMES, MIN_SAMPLES, NOMINAL_PERIOD, RING,
};

/// The frame period from compositor tick times: the median of the last intervals.
#[derive(Clone, Debug)]
pub struct PeriodEstimator {
    ring: [i64; RING],
    len: usize,
    head: usize,
    last: Option<i64>,
}

impl Default for PeriodEstimator {
    fn default() -> Self {
        Self::new()
    }
}

impl PeriodEstimator {
    pub fn new() -> Self {
        Self {
            ring: [0; RING],
            len: 0,
            head: 0,
            last: None,
        }
    }

    /// The compositor ticked at `at` (100 ns). An interval of 0 or less, or longer than 100 ms, is not
    /// kept.
    pub fn tick(&mut self, at: i64) {
        if let Some(last) = self.last {
            let interval = at - last;
            if interval > 0 && interval <= MAX_INTERVAL {
                self.ring[self.head] = interval;
                self.head = (self.head + 1) % RING;
                self.len = (self.len + 1).min(RING);
            }
        }
        self.last = Some(at);
    }

    /// The clock was parked: the next tick starts a new interval. The measured period stays (the
    /// display has not changed).
    pub fn interrupted(&mut self) {
        self.last = None;
    }

    /// The period, 100 ns: the median of the measured intervals, [`NOMINAL_PERIOD`] before there are
    /// enough.
    pub fn period(&self) -> i64 {
        if self.len < MIN_SAMPLES {
            return NOMINAL_PERIOD;
        }
        let mut sorted = [0i64; RING];
        sorted[..self.len].copy_from_slice(&self.ring[..self.len]);
        let sorted = &mut sorted[..self.len];
        sorted.sort_unstable();
        let mid = sorted.len() / 2;
        if sorted.len() % 2 == 1 {
            sorted[mid]
        } else {
            (sorted[mid - 1] + sorted[mid]) / 2
        }
    }
}

/// What the clock thread decides per wake-up, apart from the waiting: the period, and the frame to post.
#[derive(Clone, Debug, Default)]
pub struct Pacer {
    estimator: PeriodEstimator,
}

impl Pacer {
    pub fn new() -> Self {
        Self::default()
    }

    /// The wait returned at `now`; `from_clock`: because the compositor clock ticked (not a timeout).
    pub fn on_wake(&mut self, now: i64, from_clock: bool) -> Frame {
        if from_clock {
            self.estimator.tick(now);
        }
        Frame {
            target: now,
            period: self.estimator.period(),
            from_timeout: !from_clock,
        }
    }

    /// The clock parks.
    pub fn parked(&mut self) {
        self.estimator.interrupted();
    }

    pub fn period(&self) -> i64 {
        self.estimator.period()
    }
}

/// How many animations run. The clock is on while the count is above 0.
#[derive(Debug, Default)]
pub struct RunCount(AtomicU32);

impl RunCount {
    /// One more animation. `true` when it is the first (the clock must start).
    pub fn acquire(&self) -> bool {
        self.0.fetch_add(1, Ordering::SeqCst) == 0
    }

    /// One animation fewer. `true` when it was the last (the clock must park). A release without an
    /// acquire changes nothing and returns `false`.
    pub fn release(&self) -> bool {
        let mut n = self.0.load(Ordering::SeqCst);
        while n > 0 {
            match self
                .0
                .compare_exchange(n, n - 1, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return n == 1,
                Err(now) => n = now,
            }
        }
        false
    }

    pub fn is_running(&self) -> bool {
        self.0.load(Ordering::SeqCst) > 0
    }

    pub fn get(&self) -> u32 {
        self.0.load(Ordering::SeqCst)
    }
}

/// The post delay in 100 ns for `frames` of a `period` frame.
pub fn post_delay_100ns(frames: f64, period: i64) -> i64 {
    let frames = if frames.is_finite() {
        frames.clamp(0.0, MAX_POST_DELAY_FRAMES)
    } else {
        0.0
    };
    (frames * period as f64).round() as i64
}

/// Where the last posted frame stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckState {
    /// Acknowledged (or none posted): the next frame may go.
    Free,
    /// In flight for less than [`ACK_TIMEOUT`]: the tick is skipped.
    Waiting,
    /// In flight for [`ACK_TIMEOUT`] or more: the next frame goes anyway.
    Overdue,
}

/// The state of the last frame message at `now`; `posted_at` is when it was posted (both QPC, 100 ns).
pub fn ack_state(pending: bool, now: i64, posted_at: i64) -> AckState {
    match pending {
        false => AckState::Free,
        true if now - posted_at >= ACK_TIMEOUT => AckState::Overdue,
        true => AckState::Waiting,
    }
}
