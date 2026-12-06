use std::sync::{
    atomic::{AtomicU32, Ordering},
    mpsc, Arc,
};
use std::time::Duration;

use super::*;

#[test]
fn the_due_time_is_negative_relative_and_never_zero() {
    let f = relative_due(1_000_000);
    assert_eq!(
        ((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)) as i64,
        -1_000_000
    );
    let f = relative_due(0);
    assert_eq!(
        ((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)) as i64,
        -1
    );
    let f = relative_due(-50);
    assert_eq!(
        ((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)) as i64,
        -1
    );
}

#[test]
fn an_armed_timer_fires_once_and_a_disarmed_one_never() {
    let (tx, rx) = mpsc::channel();
    let count = Arc::new(AtomicU32::new(0));
    let c = count.clone();
    let timer = OneShot::new(move || {
        c.fetch_add(1, Ordering::SeqCst);
        let _ = tx.send(());
    })
    .expect("timer");
    let handle = timer.handle();
    assert!(
        rx.recv_timeout(Duration::from_millis(60)).is_err(),
        "not armed: nothing fires"
    );
    handle.arm(100_000);
    rx.recv_timeout(Duration::from_secs(2)).expect("fires");
    assert!(
        rx.recv_timeout(Duration::from_millis(60)).is_err(),
        "one shot"
    );
    handle.arm(10_000_000);
    handle.disarm();
    assert!(
        rx.recv_timeout(Duration::from_millis(100)).is_err(),
        "disarmed"
    );
    drop(timer);
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[test]
fn a_callback_that_rearms_while_the_timer_is_dropped_leaves_nothing_armed() {
    use std::sync::Mutex;
    let count = Arc::new(AtomicU32::new(0));
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let handle_cell: Arc<Mutex<Option<TimerHandle>>> = Arc::new(Mutex::new(None));
    let (c, h) = (count.clone(), handle_cell.clone());
    let timer = OneShot::new(move || {
        c.fetch_add(1, Ordering::SeqCst);
        let _ = entered_tx.send(());
        // Held here until the owner is dropping the timer, then re-arms like the feed's `on_deadline` does.
        let _ = release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5));
        if let Some(handle) = *h.lock().unwrap() {
            handle.arm(10_000);
        }
    })
    .expect("timer");
    *handle_cell.lock().unwrap() = Some(timer.handle());
    timer.handle().arm(100_000);
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the callback runs");
    let dropper = std::thread::spawn(move || drop(timer));
    // The drop is waiting for the callback; let the callback go on and re-arm.
    std::thread::sleep(Duration::from_millis(50));
    release_tx.send(()).unwrap();
    dropper.join().expect("the drop returns");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        count.load(Ordering::SeqCst),
        1,
        "the re-arm after the drop began did nothing"
    );
}
