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

const STOPPED_N: u32 = SERVICE_NOTIFY_STOPPED.0;
const RUNNING_N: u32 = SERVICE_NOTIFY_RUNNING.0;

/// Plays the notifications in order from the state a new subscription starts in; the result is the rebuild flags.
fn play(notifications: &[u32]) -> Vec<bool> {
    let mut stopped = false;
    notifications
        .iter()
        .map(|&n| {
            let (now, rebuild) = transition(stopped, n);
            stopped = now;
            rebuild
        })
        .collect()
}

#[test]
fn the_first_report_of_a_running_service_does_not_rebuild() {
    assert_eq!(play(&[RUNNING_N]), [false]);
    // A flagless first notification is no stop either.
    assert_eq!(play(&[0]), [false]);
    // Nor are the pending steps of a service that is already up.
    assert_eq!(play(&[RUNNING_N, 0x2, 0x4 | 0x10, RUNNING_N]), [false; 4]);
}

#[test]
fn a_rebuild_is_for_the_service_coming_back_after_a_stop() {
    // Stop, the pending steps of the restart, then running: one rebuild, on the running report.
    assert_eq!(
        play(&[RUNNING_N, 0x4, STOPPED_N, 0x2, RUNNING_N]),
        [false, false, false, false, true]
    );
    // A subscription made while the service is down: its first report is the stop.
    assert_eq!(play(&[STOPPED_N, RUNNING_N]), [false, true]);
    // A flagless notification after a stop counts as the service back.
    assert_eq!(play(&[STOPPED_N, 0]), [false, true]);
    // A second running report right after a rebuild changes nothing.
    assert_eq!(
        play(&[STOPPED_N, RUNNING_N, RUNNING_N]),
        [false, true, false]
    );
    // Two restarts, two rebuilds.
    assert_eq!(
        play(&[RUNNING_N, STOPPED_N, RUNNING_N, STOPPED_N, RUNNING_N]),
        [false, false, true, false, true]
    );
}

#[test]
fn a_stop_with_pending_bits_is_still_a_stop_and_running_wins_a_tie() {
    assert_eq!(play(&[STOPPED_N | 0x10, RUNNING_N]), [false, true]);
    assert_eq!(transition(true, STOPPED_N | RUNNING_N), (false, true));
    // Pending steps keep the state they find.
    assert_eq!(transition(true, 0x2), (true, false));
    assert_eq!(transition(false, 0x4), (false, false));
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
