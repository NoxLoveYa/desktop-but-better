use std::time::Instant;

use super::*;

/// A thread that ends when the returned sender is used or dropped.
fn held_thread() -> (mpsc::Sender<()>, JoinHandle<()>) {
    let (tx, rx) = mpsc::channel::<()>();
    let handle = thread::spawn(move || {
        let _ = rx.recv();
    });
    (tx, handle)
}

#[test]
fn nothing_to_join_is_done_at_once() {
    assert!(join_within(Vec::new(), Duration::ZERO));
}

#[test]
fn threads_that_end_in_time_are_joined() {
    let (tx_a, a) = held_thread();
    let (tx_b, b) = held_thread();
    let release = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        let _ = tx_a.send(());
        let _ = tx_b.send(());
    });
    assert!(join_within(vec![a, b], Duration::from_secs(10)));
    release.join().unwrap();
}

#[test]
fn a_thread_that_never_ends_costs_the_limit_not_a_hang() {
    let (tx, stuck) = held_thread();
    let began = Instant::now();
    assert!(!join_within(vec![stuck], Duration::from_millis(100)));
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "the wait is bounded by the limit"
    );
    // Let the thread (and the helper joining it) end.
    drop(tx);
}

#[test]
fn the_limit_is_for_all_the_threads_together() {
    let held: Vec<_> = (0..4).map(|_| held_thread()).collect();
    let (senders, handles): (Vec<_>, Vec<_>) = held.into_iter().unzip();
    let began = Instant::now();
    assert!(!join_within(handles, Duration::from_millis(150)));
    let took = began.elapsed();
    assert!(
        took >= Duration::from_millis(100) && took < Duration::from_secs(5),
        "four stuck threads cost one limit, took {took:?}"
    );
    drop(senders);
}

#[test]
fn track_forgets_the_finished_threads() {
    // One test touches the global list: the others call `join_within` on their own handles.
    let finished = thread::spawn(|| {});
    while !finished.is_finished() {
        thread::yield_now();
    }
    let (tx, running) = held_thread();
    track(Some(finished));
    track(None);
    track(Some(running));
    assert_eq!(PENDING.lock().unwrap().len(), 1, "the finished one went");
    drop(tx);
    assert!(join_all(Duration::from_secs(10)));
    assert!(PENDING.lock().unwrap().is_empty());
}
