//! The thread-pool waits: no thread and no wake-up while nothing is armed, one callback per arm, a closer that never
//! makes its caller wait.

use std::{
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

use windows::Win32::System::Threading::SetEvent;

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

#[test]
fn the_closer_returns_at_once_and_releases_what_it_holds_when_the_event_is_signalled() {
    let drops = Arc::new(AtomicU32::new(0));
    let event = Event::new(false).expect("event");
    let (tx, rx) = mpsc::channel();
    let started = std::time::Instant::now();
    let taken = release_when_signalled(event, Counted(drops.clone()), |handle| {
        let _ = tx.send(handle.0 as isize);
        true
    });
    assert!(taken);
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "the caller does not wait for the event"
    );
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(
        drops.load(Ordering::SeqCst),
        0,
        "held until the event is signalled"
    );
    let handle = rx.recv().expect("the registered event");
    // SAFETY: the event is still open: nothing closes it before it is signalled.
    unsafe { SetEvent(windows::Win32::Foundation::HANDLE(handle as *mut _)) }.expect("set");
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while drops.load(Ordering::SeqCst) == 0 {
        assert!(std::time::Instant::now() < deadline, "the closer never ran");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[test]
fn a_registration_that_fails_releases_what_was_held_and_says_so() {
    let drops = Arc::new(AtomicU32::new(0));
    let event = Event::new(false).expect("event");
    assert!(!release_when_signalled(
        event,
        Counted(drops.clone()),
        |_| false
    ));
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}
