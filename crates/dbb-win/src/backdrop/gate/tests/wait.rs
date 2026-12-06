//! The thread-pool waits: no thread and no wake-up while nothing is armed, one callback per arm, a closer that never
//! makes its caller wait.

use std::{
    sync::{
        atomic::{AtomicU32, AtomicU64, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

use windows::Win32::{Foundation::HANDLE, System::Threading::SetEvent};

use super::*;

/// Counts its drops.
struct Counted(Arc<AtomicU32>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn an_armed_wait_runs_once_per_signal_and_an_unarmed_one_never() {
    let (tx, rx) = mpsc::channel();
    let wait = PoolWait::new(move || {
        let _ = tx.send(());
    })
    .expect("wait");
    let handle = wait.handle();
    let event = wait.event();
    // SAFETY: the event lives with the wait.
    unsafe { SetEvent(event) }.expect("set");
    assert!(
        rx.recv_timeout(Duration::from_millis(60)).is_err(),
        "not armed: nothing runs"
    );
    // The signal that was left set is taken by the arm.
    assert_eq!(handle.arm(), Some(event));
    rx.recv_timeout(Duration::from_secs(2)).expect("runs");
    // SAFETY: as above.
    unsafe { SetEvent(event) }.expect("set");
    assert!(
        rx.recv_timeout(Duration::from_millis(60)).is_err(),
        "one callback per arm"
    );
    handle.arm();
    rx.recv_timeout(Duration::from_secs(2)).expect("runs again");
    handle.arm();
    handle.disarm();
    // SAFETY: as above.
    unsafe { SetEvent(event) }.expect("set");
    assert!(
        rx.recv_timeout(Duration::from_millis(100)).is_err(),
        "disarmed"
    );
}

/// A fake fence: the value it has completed.
type Fence = Arc<AtomicU64>;

/// The handle of `event`, to signal it as a fence does.
fn raw(event: &Event) -> HANDLE {
    event.0
}

/// Signals `event` as a fence that reached a value does.
fn signal(event: HANDLE) {
    // SAFETY: the event is still open in these tests: nothing closes it before the fence is past what was registered.
    unsafe { SetEvent(event) }.expect("set");
}

fn wait_for_drops(drops: &AtomicU32, n: u32) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while drops.load(Ordering::SeqCst) < n {
        assert!(std::time::Instant::now() < deadline, "the closer never ran");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_closer_returns_at_once_and_closes_only_when_the_fence_is_past_the_highest_value() {
    let drops = Arc::new(AtomicU32::new(0));
    let fence: Fence = Arc::new(AtomicU64::new(0));
    let event = Event::new(false).expect("event");
    let handle = raw(&event);
    let reads = fence.clone();
    let started = std::time::Instant::now();
    assert!(release_after(event, Counted(drops.clone()), 5, move |_| {
        reads.load(Ordering::SeqCst)
    }));
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "the caller does not wait for the fence"
    );
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(
        drops.load(Ordering::SeqCst),
        0,
        "held until the fence is there"
    );
    // The fence signals the event for the lower value first (the registration of an earlier probe that gave up): the
    // event stays open for the registration of the higher one.
    fence.store(3, Ordering::SeqCst);
    signal(handle);
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(
        drops.load(Ordering::SeqCst),
        0,
        "woken by a lower value: nothing closed"
    );
    // Again, a second lower registration (two timeouts in a row).
    signal(handle);
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(drops.load(Ordering::SeqCst), 0, "still not at the highest");
    fence.store(5, Ordering::SeqCst);
    signal(handle);
    wait_for_drops(&drops, 1);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[test]
fn the_closer_closes_at_once_when_the_fence_is_past_already() {
    let drops = Arc::new(AtomicU32::new(0));
    let event = Event::new(false).expect("event");
    assert!(release_after(event, Counted(drops.clone()), 4, |_| 4));
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    // Nothing registered: nothing to wait for.
    let event = Event::new(false).expect("event");
    assert!(release_after(event, Counted(drops.clone()), 0, |_| 0));
    assert_eq!(drops.load(Ordering::SeqCst), 2);
}

/// A wait on a fake fence whose closure counts its drops (the closure goes to the closer with the event, and is dropped
/// when the event is closed), the fence and the number of drops.
fn fenced_wait() -> (PoolWait, Fence, Arc<AtomicU32>) {
    let drops = Arc::new(AtomicU32::new(0));
    let fence: Fence = Arc::new(AtomicU64::new(0));
    let (counted, reads) = (Counted(drops.clone()), fence.clone());
    let wait = PoolWait::fenced(
        || {},
        move || {
            let _ = &counted;
            reads.load(Ordering::SeqCst)
        },
    )
    .expect("wait");
    (wait, fence, drops)
}

/// A slot wait that is stopped (dropped) while fence B owes a registered value keeps its event open until fence B is past
/// it, and never makes the dropping thread wait.
#[test]
fn a_slot_wait_stopped_with_a_pending_registration_is_closed_only_after_it() {
    let (wait, fence, drops) = fenced_wait();
    let event = wait.event();
    // Two registrations, as a blocked frame makes them one after the other (the second one for a higher value).
    assert!(wait.handle().arm_for(4, |_| true));
    assert!(wait.handle().arm_for(7, |_| true));
    let started = std::time::Instant::now();
    drop(wait);
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "the drop does not wait for the fence"
    );
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(drops.load(Ordering::SeqCst), 0, "fence B is behind: open");
    fence.store(4, Ordering::SeqCst);
    signal(event);
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(
        drops.load(Ordering::SeqCst),
        0,
        "the lower value signalled first: still open for the higher"
    );
    fence.store(7, Ordering::SeqCst);
    signal(event);
    wait_for_drops(&drops, 1);
}

/// A wait whose registered values were all reached is closed by the drop itself.
#[test]
fn a_slot_wait_stopped_after_its_values_were_reached_is_closed_at_once() {
    let (wait, fence, drops) = fenced_wait();
    assert!(wait.handle().arm_for(3, |_| true));
    fence.store(3, Ordering::SeqCst);
    drop(wait);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    // Never registered, never armed.
    let (wait, _, drops) = fenced_wait();
    drop(wait);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

/// A registration the fence refuses does not count: the event is not held for a value nothing will signal.
#[test]
fn a_refused_registration_is_not_waited_for() {
    let (wait, _, drops) = fenced_wait();
    assert!(!wait.handle().arm_for(9, |_| false));
    drop(wait);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}
