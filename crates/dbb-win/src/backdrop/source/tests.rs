use super::*;

#[test]
fn wake_is_callable_from_clones() {
    let n = Arc::new(AtomicU64::new(0));
    let n2 = n.clone();
    let wake = Wake::new(move || {
        n2.fetch_add(1, Ordering::SeqCst);
    });
    let w2 = wake.clone();
    wake.call();
    w2.call();
    assert_eq!(n.load(Ordering::SeqCst), 2);
}

#[test]
fn counters_start_at_zero_and_read_back() {
    let c = SourceCounters::default();
    assert_eq!((c.os_frames(), c.published()), (0, 0));
    c.os_frames.fetch_add(3, Ordering::Relaxed);
    c.published.fetch_add(2, Ordering::Relaxed);
    assert_eq!((c.os_frames(), c.published()), (3, 2));
}

#[test]
fn a_closed_capture_is_remembered_until_the_next_session() {
    let c = SourceCounters::default();
    assert!(!c.is_closed());
    c.closed.store(true, Ordering::Release);
    assert!(c.is_closed());
    c.reset_closed();
    assert!(!c.is_closed());
    c.device_removed.store(true, Ordering::Release);
    assert!(
        c.is_closed(),
        "a removed capture device ends the session too"
    );
    c.reset_closed();
    assert!(!c.is_closed());
}

#[test]
fn the_default_hide_mode_is_cloak() {
    assert_eq!(HideMode::default(), HideMode::Cloak);
}
