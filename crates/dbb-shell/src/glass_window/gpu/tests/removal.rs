//! A removed device (a driver reset): when the replacement starts, who must have let go of the old device first, and the
//! device watch on a real headless device.

use crate::glass_window::gpu::device::{build_shared, pending_loss, recovered, Loss, CURRENT};
use crate::glass_window::gpu::warm::{begin_rebuild, is_running, Finisher, Rebuild, Warm};
use dbb_win::surface::LayerDevice;
use std::rc::Rc;
use std::sync::{
    atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
    Mutex,
};
use std::time::{Duration, Instant};

struct State {
    slot: Mutex<Warm<u32>>,
    retries: AtomicU8,
    replacing: AtomicBool,
    rebuilding: AtomicBool,
}

impl State {
    fn new(slot: Warm<u32>) -> Self {
        Self {
            slot: Mutex::new(slot),
            retries: AtomicU8::new(0),
            replacing: AtomicBool::new(false),
            rebuilding: AtomicBool::new(false),
        }
    }

    fn begin(&self, loss: Option<Loss>) -> Rebuild {
        begin_rebuild(
            loss,
            &self.slot,
            &self.retries,
            &self.replacing,
            &self.rebuilding,
        )
    }
}

fn lost(removed: bool, holders: usize) -> Option<Loss> {
    Some(Loss { removed, holders })
}

#[test]
fn a_removed_device_with_an_idle_slot_and_no_holder_starts_the_replacement_with_its_retries() {
    let s = State::new(Warm::Idle);
    assert_eq!(s.begin(lost(true, 0)), Rebuild::Started);
    assert!(is_running(&s.slot), "windows wait for the worker");
    assert_eq!(
        s.retries.load(Ordering::SeqCst),
        3,
        "the driver may still be resetting"
    );
    assert!(s.replacing.load(Ordering::SeqCst));
    assert!(
        s.rebuilding.load(Ordering::SeqCst),
        "the worker waits before it builds"
    );
}

#[test]
fn an_adapter_switch_does_not_wait_and_retries_once() {
    let s = State::new(Warm::Idle);
    assert_eq!(s.begin(lost(false, 0)), Rebuild::Started);
    assert_eq!(s.retries.load(Ordering::SeqCst), 1);
    assert!(s.replacing.load(Ordering::SeqCst));
    assert!(
        !s.rebuilding.load(Ordering::SeqCst),
        "the device is alive: nothing to wait for"
    );
}

#[test]
fn nothing_starts_while_a_render_holds_the_old_device() {
    let s = State::new(Warm::Idle);
    assert_eq!(s.begin(lost(true, 2)), Rebuild::Held(2));
    assert!(matches!(*s.slot.lock().unwrap(), Warm::Idle));
    assert_eq!(s.retries.load(Ordering::SeqCst), 0);
    assert!(!s.replacing.load(Ordering::SeqCst));
    assert!(!s.rebuilding.load(Ordering::SeqCst));
}

#[test]
fn a_device_that_is_fine_or_a_slot_that_is_taken_starts_nothing() {
    let s = State::new(Warm::Idle);
    assert_eq!(s.begin(None), Rebuild::NotNeeded);
    assert!(matches!(*s.slot.lock().unwrap(), Warm::Idle));
    for taken in [
        Warm::Running,
        Warm::Ready(Ok(1)),
        Warm::Ready(Err("no adapter".into())),
        Warm::Abandoned,
        Warm::Failed,
    ] {
        let s = State::new(taken);
        assert_eq!(s.begin(lost(true, 0)), Rebuild::NotNeeded);
        assert_eq!(s.retries.load(Ordering::SeqCst), 0);
        assert!(!s.replacing.load(Ordering::SeqCst));
        assert!(!s.rebuilding.load(Ordering::SeqCst));
    }
}

#[test]
fn the_replacement_starts_once_for_all_the_windows() {
    let s = State::new(Warm::Idle);
    assert_eq!(s.begin(lost(true, 0)), Rebuild::Started);
    for _ in 0..3 {
        assert_eq!(s.begin(lost(true, 0)), Rebuild::NotNeeded);
    }
}

#[test]
fn the_replacement_starts_when_the_last_holder_of_the_old_device_lets_go() {
    // The old device, the app's reference gone (`retire_lost`), and two windows' renders.
    let old = Rc::new(7u32);
    let weak = Rc::downgrade(&old);
    let second = old.clone();
    let s = State::new(Warm::Idle);
    assert_eq!(s.begin(Some(Loss::of(&weak, true))), Rebuild::Held(2));
    drop(old);
    assert_eq!(s.begin(Some(Loss::of(&weak, true))), Rebuild::Held(1));
    drop(second);
    assert_eq!(Loss::of(&weak, true).holders, 0);
    assert_eq!(s.begin(Some(Loss::of(&weak, true))), Rebuild::Started);
}

static NOTIFIED: AtomicUsize = AtomicUsize::new(0);

fn notify() {
    NOTIFIED.fetch_add(1, Ordering::SeqCst);
}

#[test]
fn a_worker_that_finds_the_slot_abandoned_after_its_wait_stores_and_tells_nothing() {
    let slot: Mutex<Warm<u32>> = Mutex::new(Warm::Abandoned);
    let before = NOTIFIED.load(Ordering::SeqCst);
    // The worker's check after the sleep: nobody waits for it, so it ends without building.
    let finisher = Finisher::new(&slot, notify);
    assert!(!is_running(&slot));
    finisher.cancel();
    assert!(matches!(*slot.lock().unwrap(), Warm::Abandoned));
    assert_eq!(NOTIFIED.load(Ordering::SeqCst), before);
}

fn wait_lost(shared: &crate::glass_window::gpu::device::Shared) {
    let limit = Instant::now() + Duration::from_secs(5);
    while !shared.is_lost() && Instant::now() < limit {
        std::thread::sleep(Duration::from_millis(10));
    }
}

// Ignored by default: the removal reaches the one D3D12 device of the test process, which the other GPU tests of this
// crate use at the same time. Run it alone: `cargo test -p dbb-shell removal -- --ignored`. Skipped without a DX12 adapter.
//
// The order of the app: the device's watch flags it lost, it leaves `CURRENT`, the windows drop their renders, and only
// then is a new device made. D3D12 gives one device per adapter to a process, so one made while a render still holds the
// removed one is not on that adapter (the software one, or none); the old test dropped the old device before it built
// the new one and so never met that.
#[test]
#[ignore = "removes the process's D3D12 device: run alone"]
fn a_removed_device_is_flagged_by_its_watch_and_replaced_only_after_the_last_holder_let_go() {
    let Ok(device) = LayerDevice::headless("dbb-shell-removal-test") else {
        return;
    };
    let shared = Rc::new(build_shared(device));
    CURRENT.with(|c| *c.borrow_mut() = Some(shared.clone()));
    let render = shared; // what a window's render holds
    assert!(!render.is_lost());
    assert!(!render.removed());
    render.simulate_removal().expect("remove");
    wait_lost(&render);
    assert!(
        render.is_lost(),
        "the watch flagged the device with no present, no submit and no wgpu call"
    );
    assert!(render.removed(), "GetDeviceRemovedReason fails now");

    let loss = pending_loss().expect("the lost device is remembered");
    assert!(loss.removed);
    assert_eq!(loss.holders, 1, "the render of a window");
    CURRENT.with(|c| assert!(c.borrow().is_none(), "nothing takes the lost device again"));

    // Held: the app does not start the worker, which would only fail.
    let s = State::new(Warm::Idle);
    assert_eq!(s.begin(Some(loss)), Rebuild::Held(1));
    // The failure the order prevents: D3D12 refuses a second device for the adapter while the removed one is
    // referenced, and wgpu then falls back to another adapter (the software one) or fails.
    let old_luid = dbb_win::gpu_pick::wgpu_luid(&render.device.adapter);
    if let Ok(second) = LayerDevice::headless("dbb-shell-removal-test") {
        assert_ne!(
            dbb_win::gpu_pick::wgpu_luid(&second.adapter),
            old_luid,
            "the removed device's adapter cannot make a new device while the old one is referenced"
        );
    }

    drop(render);
    let loss = pending_loss().expect("lost until a new device is installed");
    assert_eq!(loss.holders, 0);
    assert_eq!(s.begin(Some(loss)), Rebuild::Started);
    let device = LayerDevice::headless("dbb-shell-removal-test")
        .expect("a new device once the old one is released");
    assert_eq!(
        dbb_win::gpu_pick::wgpu_luid(&device.adapter),
        old_luid,
        "on the same adapter again"
    );
    let shared = build_shared(device);
    assert!(!shared.is_lost(), "the replacement is a fresh device");
    recovered();
    assert!(pending_loss().is_none(), "installed: the loss is over");
}
