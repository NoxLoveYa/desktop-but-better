//! What the tracker shares with the source on the UI thread: the region it lays out for, its
//! counters, the animation clock's counters and the acknowledgement counter of the commands the
//! source waits on.

use std::{
    sync::{
        atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering},
        Arc, Condvar, Mutex,
    },
    time::Duration,
};

use super::super::{
    anim::{clock::ClockShared, probe::LandingProbe},
    geometry::Region,
    windows_set::WinEntry,
};

/// Counters the tracker keeps. All are monotonic except `thumbs`.
#[derive(Debug, Default)]
pub struct TrackerStats {
    /// Window list rebuilds.
    pub rebuilds: AtomicU64,
    /// Thumbnails registered by them.
    pub registered: AtomicU64,
    /// Location changes applied as two rectangles.
    pub moves: AtomicU64,
    /// Location changes of windows that do not reach the region.
    pub ignored_moves: AtomicU64,
    /// Nanoseconds spent in the handler (rebuilds and moves; wall time, DWM calls included).
    pub busy_ns: AtomicU64,
    /// TSC cycles the tracker thread used inside the handler: the CPU of the tracker, which
    /// `busy_ns` overstates.
    pub busy_cycles: AtomicU64,
    /// Open animations started.
    pub opens: AtomicU64,
    /// Hide animations started.
    pub hides: AtomicU64,
    /// Close animations started.
    pub closes: AtomicU64,
    /// Minimise animations started.
    pub minimizes: AtomicU64,
    /// Restore (from minimised) animations started.
    pub restores: AtomicU64,
    /// Maximise animations started.
    pub maximizes: AtomicU64,
    /// Restore-down animations started.
    pub restore_downs: AtomicU64,
    /// Clock ticks the tracker handled.
    pub ticks: AtomicU64,
    /// Nanoseconds spent in them (the pose updates).
    pub tick_ns: AtomicU64,
    /// Thumbnails registered now (after each change): the leak check of the animation test.
    pub thumbs: AtomicUsize,
    /// The landing latency estimate in 100 ns (`i64::MIN`: none yet; [`TrackerStats::landing_estimate`]).
    pub landing_est_100ns: AtomicI64,
    /// Landing samples taken into a burst.
    pub landing_samples: AtomicU64,
    /// Landing samples rejected as out of range.
    pub landing_rejected: AtomicU64,
    /// Times the landing probe was armed (one per animation tick; 0 while nothing animates).
    pub probe_arms: AtomicU64,
}

impl TrackerStats {
    /// The landing latency estimate in 100 ns, once an animation burst has given one.
    pub fn landing_estimate(&self) -> Option<i64> {
        match self.landing_est_100ns.load(Ordering::Relaxed) {
            i64::MIN => None,
            e => Some(e),
        }
    }
}

/// What the tracker shares with the source.
pub struct TrackerShared {
    /// The region to lay out for; read by the tracker on [`Command::Region`](super::Command).
    pub region: Mutex<Region>,
    /// The region the thumbnails are laid out for now: what the tracker built its list for, set by it before it
    /// acknowledges a [`Command::Region`](super::Command). The capture session tags its frames with it, so the
    /// source never waits for the tracker to move a region (a frame captured before the layout keeps the old one).
    pub laid_out: Arc<Mutex<Region>>,
    /// Counters.
    pub stats: TrackerStats,
    /// The landing probe: the tracker arms it at every tick, the capture handler of the mirror feeds it
    /// every frame.
    pub probe: Arc<LandingProbe>,
    /// The window list of the last rebuild.
    pub last_list: Mutex<Vec<WinEntry>>,
    /// Count of acknowledged commands (`Region`, `Pause`, `Resume`) the tracker has finished.
    ack: (Mutex<u64>, Condvar),
    /// The animation clock's counters, set when the tracker thread has made the clock.
    pub clock: Mutex<Option<Arc<ClockShared>>>,
    /// Why the animation clock could not start (no animations then), if it could not.
    pub clock_error: Mutex<Option<String>>,
    /// The taskbar button minimises and restores scale about, when something knows it (nothing in
    /// the product yet; the spike's acceptance test measures it from a minimise and puts it here).
    /// `None`: the middle of the taskbar's top edge.
    pub button: Mutex<Option<(f32, f32)>>,
}

impl std::fmt::Debug for TrackerShared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrackerShared")
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl TrackerShared {
    /// State for a tracker that starts with `region`.
    pub fn new(region: Region) -> Self {
        let stats = TrackerStats::default();
        stats.landing_est_100ns.store(i64::MIN, Ordering::Relaxed);
        Self {
            region: Mutex::new(region),
            laid_out: Arc::new(Mutex::new(region)),
            stats,
            probe: Arc::new(LandingProbe::default()),
            last_list: Mutex::new(Vec::new()),
            ack: (Mutex::new(0), Condvar::new()),
            clock: Mutex::new(None),
            clock_error: Mutex::new(None),
            button: Mutex::new(None),
        }
    }

    /// Waits until `count` acknowledged commands are done (at most `timeout`).
    pub fn wait_ack(&self, count: u64, timeout: Duration) -> bool {
        let guard = self.ack.0.lock().unwrap_or_else(|p| p.into_inner());
        let (guard, _) = self
            .ack
            .1
            .wait_timeout_while(guard, timeout, |done| *done < count)
            .unwrap_or_else(|p| p.into_inner());
        *guard >= count
    }

    /// Counts one finished acknowledged command.
    pub(super) fn acknowledge(&self) {
        *self.ack.0.lock().unwrap_or_else(|p| p.into_inner()) += 1;
        self.ack.1.notify_all();
    }
}

#[cfg(test)]
mod tests {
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
}
