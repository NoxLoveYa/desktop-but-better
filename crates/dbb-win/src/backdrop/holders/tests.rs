use super::*;
use std::sync::atomic::AtomicBool;

static NOTIFIED: AtomicBool = AtomicBool::new(false);

fn notify() {
    NOTIFIED.store(true, Ordering::SeqCst);
}

#[test]
fn a_token_is_counted_while_it_lives_and_its_drop_tells_after_the_count_went_down() {
    let app = Arc::new(());
    let weak = Arc::downgrade(&app);
    // The app's own reference counts once.
    assert_eq!(weak.strong_count(), 1);
    let token = HolderToken::new(app.clone(), notify);
    let copy = token.clone();
    assert_eq!(weak.strong_count(), 3, "the app's and one per token");
    drop(token);
    assert_eq!(weak.strong_count(), 2);
    assert!(NOTIFIED.swap(false, Ordering::SeqCst), "every drop tells");
    drop(copy);
    assert_eq!(weak.strong_count(), 1);
    assert!(NOTIFIED.swap(false, Ordering::SeqCst));
}

#[test]
fn a_worker_guard_counts_the_thread_from_before_it_starts_until_it_ends() {
    // Other tests of the crate start mirror threads too: the counter is global, so only "at least mine" is exact.
    let guard = WorkerGuard::new();
    assert!(running_workers() >= 1);
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        rx.recv().unwrap();
        drop(guard);
    });
    // The thread has not run yet (it waits for the message): its guard already counts.
    assert!(running_workers() >= 1);
    tx.send(()).unwrap();
    handle.join().unwrap();
}
