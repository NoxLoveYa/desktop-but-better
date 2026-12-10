use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

fn counter() -> (Callback, Arc<AtomicU32>) {
    let count = Arc::new(AtomicU32::new(0));
    let seen = count.clone();
    (
        Arc::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }),
        count,
    )
}

#[test]
fn the_registry_says_when_it_gets_its_first_and_loses_its_last() {
    let mut r = Registry::new();
    let ((a, _), (b, _)) = (counter(), counter());
    let (ida, first) = r.add(a);
    assert!(first);
    let (idb, first) = r.add(b);
    assert!(!first && idb != ida);
    assert!(!r.remove(ida));
    assert!(r.remove(idb));
    // A removed id removed again changes nothing; a new callback is the first again.
    assert!(r.remove(idb));
    assert!(r.add(counter().0).1);
}

#[test]
fn every_registered_callback_is_called() {
    let mut r = Registry::new();
    let (a, seen_a) = counter();
    let (b, seen_b) = counter();
    let (ida, _) = r.add(a);
    r.add(b);
    for c in r.callbacks() {
        c();
    }
    r.remove(ida);
    for c in r.callbacks() {
        c();
    }
    assert_eq!(
        (seen_a.load(Ordering::SeqCst), seen_b.load(Ordering::SeqCst)),
        (1, 2)
    );
}

#[test]
fn only_stopped_and_running_rebuild() {
    assert!(wants_rebuild(SERVICE_NOTIFY_STOPPED.0));
    assert!(wants_rebuild(SERVICE_NOTIFY_RUNNING.0));
    assert!(wants_rebuild(SERVICE_NOTIFY_STOPPED.0 | 0x10));
    assert!(wants_rebuild(0));
    // START_PENDING (2), STOP_PENDING (4), CONTINUE_PENDING (0x10) and PAUSE_PENDING (0x20) alone do not.
    for pending in [0x2, 0x4, 0x10, 0x20, 0x2 | 0x4] {
        assert!(!wants_rebuild(pending), "{pending:#x}");
    }
}

#[test]
fn the_service_errors_are_recognised() {
    for hr in [
        0x8889_0010_u32,
        0x8007_06BA,
        0x8007_06BE,
        0x8001_0108,
        0x8001_0007,
    ] {
        assert!(is_service_error(hr as i32), "{hr:#x}");
    }
    // AUDCLNT_E_DEVICE_INVALIDATED, E_FAIL, S_OK and E_NOINTERFACE are not.
    for hr in [0x8889_0004_u32, 0x8000_4005, 0, 0x8000_4002] {
        assert!(!is_service_error(hr as i32), "{hr:#x}");
    }
}

/// Subscribing only reads the status of a service. The statics are shared with the audio service's own tests, so this
/// checks only that watches can be made and dropped in any order.
#[test]
fn watches_come_and_go_without_a_trace() {
    let one = watch(|| {});
    let two = watch(|| {});
    drop(one);
    drop(two);
}
