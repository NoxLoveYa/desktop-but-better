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

#[test]
fn an_ending_worker_lowers_its_count_before_the_end_hook_runs() {
    // A counter and a hook of this test only (the global ones are shared with the other tests).
    static LOCAL: AtomicUsize = AtomicUsize::new(0);
    static HOOK_SAW: AtomicUsize = AtomicUsize::new(usize::MAX);
    static HOOK_RAN: AtomicBool = AtomicBool::new(false);
    fn hook() {
        HOOK_SAW.store(LOCAL.load(Ordering::SeqCst), Ordering::SeqCst);
        HOOK_RAN.store(true, Ordering::SeqCst);
    }
    LOCAL.store(2, Ordering::SeqCst);
    end_worker(&LOCAL, Some(hook));
    assert_eq!(LOCAL.load(Ordering::SeqCst), 1, "one worker less");
    assert!(HOOK_RAN.load(Ordering::SeqCst), "the end hook ran");
    assert_eq!(
        HOOK_SAW.load(Ordering::SeqCst),
        1,
        "the hook saw the count already lowered"
    );
    end_worker(&LOCAL, None);
    assert_eq!(
        LOCAL.load(Ordering::SeqCst),
        0,
        "no hook set: still counted"
    );
}
