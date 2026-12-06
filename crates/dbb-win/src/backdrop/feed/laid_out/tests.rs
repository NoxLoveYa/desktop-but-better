use std::sync::Arc;

use super::*;

fn region(x: i32) -> Region {
    Region {
        x,
        y: 0,
        w: 300,
        h: 60,
    }
}

/// The tracker's write of a new layout releases a slow interval at once; a write with no session (before the feed starts,
/// after it ended) only stores the region.
#[test]
fn a_region_change_restores_fast_at_once() {
    use std::sync::atomic::{AtomicU64, Ordering};

    let laid = LaidOut::new(region(0));
    let sets = Arc::new(AtomicU64::new(0));
    let switch = Arc::new(IntervalSwitch::new(10_000, 1_000_000));
    let seen = sets.clone();
    switch.attach(Box::new(move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
        true
    }));
    laid.set(region(5));
    assert_eq!(*laid.lock().unwrap(), region(5), "no session yet");
    laid.attach(&switch);
    assert!(switch.slow(switch.kicks()));
    laid.set(region(10));
    assert!(!switch.is_slow(), "fast at once");
    assert_eq!(*laid.lock().unwrap(), region(10));
    assert_eq!(sets.load(Ordering::SeqCst), 2, "slow, then fast");
    // The feed ended: the weak link is dead and a write is only a write.
    drop(switch);
    laid.set(region(20));
    assert_eq!(*laid.lock().unwrap(), region(20));
}
