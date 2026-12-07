//! A removed device (a driver reset): when the replacement starts, and the device watch on a real headless device.

use crate::glass_window::gpu::device::build_shared;
use crate::glass_window::gpu::warm::{begin_rebuild, is_running, Warm};
use dbb_win::surface::LayerDevice;
use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    Mutex,
};
use std::time::{Duration, Instant};

fn state(slot: Warm<u32>) -> (Mutex<Warm<u32>>, AtomicU8, AtomicBool) {
    (Mutex::new(slot), AtomicU8::new(0), AtomicBool::new(false))
}

#[test]
fn a_lost_device_with_an_idle_slot_starts_the_replacement_with_its_retries() {
    let (slot, retries, rebuilding) = state(Warm::Idle);
    assert!(begin_rebuild(true, &slot, &retries, &rebuilding));
    assert!(is_running(&slot), "windows wait for the worker");
    assert_eq!(
        retries.load(Ordering::SeqCst),
        3,
        "the driver may still be resetting"
    );
    assert!(
        rebuilding.load(Ordering::SeqCst),
        "the worker waits before it builds"
    );
}

#[test]
fn a_device_that_is_fine_or_a_slot_that_is_taken_starts_nothing() {
    let (slot, retries, rebuilding) = state(Warm::Idle);
    assert!(!begin_rebuild(false, &slot, &retries, &rebuilding));
    assert!(matches!(*slot.lock().unwrap(), Warm::Idle));
    for taken in [
        Warm::Running,
        Warm::Ready(Ok(1)),
        Warm::Ready(Err("no adapter".into())),
        Warm::Abandoned,
        Warm::Failed,
    ] {
        let (slot, retries, rebuilding) = state(taken);
        assert!(!begin_rebuild(true, &slot, &retries, &rebuilding));
        assert_eq!(retries.load(Ordering::SeqCst), 0);
        assert!(!rebuilding.load(Ordering::SeqCst));
    }
}

#[test]
fn the_replacement_starts_once_for_all_the_windows() {
    let (slot, retries, rebuilding) = state(Warm::Idle);
    assert!(begin_rebuild(true, &slot, &retries, &rebuilding));
    for _ in 0..3 {
        assert!(!begin_rebuild(true, &slot, &retries, &rebuilding));
    }
}

// Ignored by default: the removal reaches the one D3D12 device of the test process, which the other GPU tests of this
// crate use at the same time. Run it alone: `cargo test -p dbb-shell removal -- --ignored`. Skipped without a DX12 adapter.
#[test]
#[ignore = "removes the process's D3D12 device: run alone"]
fn a_removed_device_is_flagged_lost_by_its_watch_and_a_new_one_works() {
    let Ok(device) = LayerDevice::headless("dbb-shell-removal-test") else {
        return;
    };
    let shared = build_shared(device);
    assert!(!shared.is_lost());
    shared.simulate_removal().expect("remove");
    let limit = Instant::now() + Duration::from_secs(5);
    while !shared.is_lost() && Instant::now() < limit {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        shared.is_lost(),
        "the watch flagged the device with no present, no submit and no wgpu call"
    );
    drop(shared);
    let device =
        LayerDevice::headless("dbb-shell-removal-test").expect("a new device after the removal");
    let shared = build_shared(device);
    assert!(!shared.is_lost(), "the replacement is a fresh device");
}
