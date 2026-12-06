//! The warm-up slot, the finisher, the display-change check and the once-only error log.

use super::*;
use crate::glass_window::gpu::device::{Active, ErrorsOnce};
use crate::glass_window::gpu::warm::{
    abandon, failure, has_failed, is_running, store, take, Finisher, Warm,
};
use std::sync::{
    atomic::{AtomicBool, AtomicU8, AtomicUsize},
    Arc, Mutex,
};

// The warm-up slot, on local slots holding a number instead of a device.

fn running() -> Mutex<Warm<u32>> {
    Mutex::new(Warm::Running)
}

#[test]
fn a_running_warm_up_makes_windows_wait_and_a_result_ends_the_wait() {
    let slot = running();
    assert!(is_running(&slot), "windows wait while the worker runs");
    assert_eq!(take(&slot), None);
    assert!(
        is_running(&slot),
        "taking from a running warm-up leaves it running"
    );

    assert!(store(&slot, Ok(7)));
    assert!(!is_running(&slot), "a finished warm-up ends the wait");
    assert_eq!(take(&slot), Some(7));
    assert!(
        matches!(*slot.lock().unwrap(), Warm::Idle),
        "the result is handed over once"
    );
    assert_eq!(take(&slot), None);
}

#[test]
fn a_failed_warm_up_is_retried_once_then_fails_and_never_hands_over_a_device() {
    let slot = running();
    let retries = AtomicU8::new(1);
    assert_eq!(
        failure(&slot, &retries),
        WarmFailure::None,
        "running: nothing failed"
    );
    assert!(store(&slot, Err("no adapter".into())));
    assert!(!is_running(&slot), "failed or not, the wait is over");
    assert!(
        has_failed(&slot),
        "windows do not build a device of their own meanwhile"
    );
    assert_eq!(take(&slot), None, "no device handed over");
    assert!(has_failed(&slot), "take leaves the failure for the app");

    assert_eq!(failure(&slot, &retries), WarmFailure::Retried);
    assert!(is_running(&slot), "the worker runs again: windows wait");
    assert_eq!(
        failure(&slot, &retries),
        WarmFailure::None,
        "one retry per failure"
    );

    assert!(store(&slot, Err("no adapter".into())));
    assert_eq!(
        failure(&slot, &retries),
        WarmFailure::Failed,
        "the second failure ends the UI"
    );
    assert!(has_failed(&slot) && !is_running(&slot));
    assert_eq!(
        failure(&slot, &retries),
        WarmFailure::Failed,
        "and stays failed"
    );
    assert_eq!(take(&slot), None);
}

#[test]
fn a_retried_warm_up_that_succeeds_hands_over_its_device() {
    let slot = running();
    let retries = AtomicU8::new(1);
    assert!(store(&slot, Err("driver".into())));
    assert_eq!(failure(&slot, &retries), WarmFailure::Retried);
    assert!(store(&slot, Ok(4)));
    assert!(!has_failed(&slot));
    assert_eq!(take(&slot), Some(4));
}

#[test]
fn the_deadlines_start_over_when_the_machine_sleeps_or_wakes_during_a_warm_up() {
    assert_eq!(warm_restart(true), Some(WARM_SLOW_MS));
    assert_eq!(
        warm_restart(false),
        None,
        "nothing to restart once it ended"
    );
}

#[test]
fn a_slow_warm_up_is_waited_for_then_stuck_ends_the_ui_and_a_finished_one_is_left_alone() {
    // The first deadline of a start with a cold driver cache: log it, keep waiting for the rest of the 60 s.
    assert_eq!(
        warm_step(true, false),
        WarmStep::Slow {
            rearm_ms: WARM_FATAL_MS - WARM_SLOW_MS
        }
    );
    // The second: stuck. Never "build the device on the UI thread": the only ways out are the result or the exit.
    assert_eq!(warm_step(true, true), WarmStep::Fatal);
    // Finished at any point (even right before the timer fired): nothing happens.
    assert_eq!(warm_step(false, false), WarmStep::Over);
    assert_eq!(warm_step(false, true), WarmStep::Over);
}

#[test]
fn a_slow_result_is_still_taken_after_the_slow_deadline() {
    // 17.5 s on the worker: the wait is not abandoned at the first deadline, so the device is used.
    let slot = running();
    assert!(is_running(&slot), "still waiting after the slow deadline");
    assert!(store(&slot, Ok(7)));
    assert!(!is_running(&slot));
    assert_eq!(take(&slot), Some(7));
}

#[test]
fn an_abandoned_warm_up_ends_the_wait_and_drops_a_late_result() {
    let slot = running();
    assert!(abandon(&slot), "it was still running");
    assert!(
        !is_running(&slot),
        "windows stop waiting and take the synchronous path"
    );
    assert!(
        !store(&slot, Ok(1)),
        "a worker finishing late has nowhere to put its device"
    );
    assert!(matches!(*slot.lock().unwrap(), Warm::Abandoned));
    assert_eq!(take(&slot), None);
    assert!(
        matches!(*slot.lock().unwrap(), Warm::Abandoned),
        "taking does not undo the abandonment"
    );
    assert!(!abandon(&slot), "nothing left to abandon");
}

#[test]
fn abandoning_after_the_result_arrived_keeps_the_result() {
    let slot = running();
    assert!(store(&slot, Ok(3)));
    assert!(!abandon(&slot));
    assert_eq!(take(&slot), Some(3));
}

static NOTIFIED: AtomicUsize = AtomicUsize::new(0);
fn notify() {
    NOTIFIED.fetch_add(1, Ordering::SeqCst);
}

#[test]
fn the_finisher_stores_the_result_and_tells_the_ui_once() {
    let slot = running();
    let before = NOTIFIED.load(Ordering::SeqCst);
    Finisher::new(&slot, notify).finish(Ok(5));
    assert_eq!(
        NOTIFIED.load(Ordering::SeqCst),
        before + 1,
        "finish notifies once, its drop does not"
    );
    assert_eq!(take(&slot), Some(5));
}

#[test]
fn a_worker_that_panics_leaves_an_error_not_a_running_slot() {
    let slot = running();
    let before = NOTIFIED.load(Ordering::SeqCst);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _finisher = Finisher::new(&slot, notify);
        panic!("driver crash");
    }));
    assert!(caught.is_err());
    assert!(!is_running(&slot), "the wait is over");
    assert!(matches!(&*slot.lock().unwrap(), Warm::Ready(Err(e)) if e == "panicked"));
    assert_eq!(
        NOTIFIED.load(Ordering::SeqCst),
        before + 1,
        "and the UI was told"
    );
    assert_eq!(take(&slot), None);
    assert!(has_failed(&slot), "a panic is a failed warm-up");
}

#[test]
fn a_worker_finishing_after_the_deadline_leaves_the_slot_abandoned() {
    let slot = running();
    assert!(abandon(&slot));
    Finisher::new(&slot, notify).finish(Ok(9));
    assert!(matches!(*slot.lock().unwrap(), Warm::Abandoned));
    assert_eq!(take(&slot), None);

    // A panic after the deadline does not bring the slot back to life either.
    let slot = running();
    assert!(abandon(&slot));
    drop(Finisher::new(&slot, notify));
    assert!(matches!(*slot.lock().unwrap(), Warm::Abandoned));
}

#[test]
fn a_display_change_flags_the_device_lost_only_for_another_known_adapter_not_tried_before() {
    let lost = Arc::new(AtomicBool::new(false));
    let mut active = Active {
        luid: Some(1),
        lost: lost.clone(),
        tried: None,
    };
    assert!(
        !active.on_pick(Some(1)),
        "the monitors are on the device's adapter"
    );
    assert!(
        !active.on_pick(None),
        "nothing drives the monitors: keep the device"
    );
    assert!(!lost.load(Ordering::Acquire));
    assert!(
        active.on_pick(Some(2)),
        "the monitors moved to another card"
    );
    assert!(
        lost.load(Ordering::Acquire),
        "the windows build a new device"
    );
    // The rebuilt device (tracked again with what was tried) is still on adapter 1: wgpu cannot use adapter 2.
    let lost = Arc::new(AtomicBool::new(false));
    let mut again = Active {
        luid: Some(1),
        lost: lost.clone(),
        tried: active.tried,
    };
    assert!(!again.on_pick(Some(2)), "the same pick is not tried twice");
    assert!(again.on_pick(Some(3)), "a different pick is");
    assert!(lost.load(Ordering::Acquire));
    // A device whose adapter is unknown is never replaced.
    let mut unknown = Active {
        luid: None,
        lost: Arc::new(AtomicBool::new(false)),
        tried: None,
    };
    assert!(!unknown.on_pick(Some(2)));
}

#[test]
fn an_uncaptured_error_is_logged_once_per_distinct_message() {
    let seen = ErrorsOnce::default();
    assert!(seen.first_time("a"));
    assert!(!seen.first_time("a"));
    assert!(seen.first_time("b"));
    assert!(!seen.first_time("b"));
    assert!(!seen.first_time("a"));
}
