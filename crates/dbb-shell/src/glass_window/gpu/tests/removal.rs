//! A removed device (a driver reset): when the replacement starts, who must have let go of the old device first, and the
//! device watch on a real headless device.

use crate::glass_window::gpu::device::{
    build_shared, count_holders, pending_loss, recovered, Expect, Loss, CURRENT,
};
use crate::glass_window::gpu::replace::fail_install;
use crate::glass_window::gpu::warm::{
    begin_rebuild, current_or_wait, failure, has_failed, is_running, take, Finisher, Rebuild, Warm,
    WarmFailure, WARM,
};
use crate::glass_window::gpu::{rebuild_lost_device, warm_running, warming};
use dbb_win::backdrop::{holders::HolderToken, GpuHandles};
use dbb_win::surface::LayerDevice;
use std::rc::Rc;
use std::sync::{
    atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
    Arc, Mutex,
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
    Some(Loss {
        removed,
        holders,
        expect: Expect {
            removed,
            ..Expect::default()
        },
    })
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

/// What the app counts after it let go of the old `Shared` (`old`, a stand-in), with its token count `count` and the
/// source threads running.
fn loss_of(old: &std::rc::Weak<u32>, tokens: &std::sync::Weak<()>, workers: usize) -> Option<Loss> {
    lost(true, count_holders(old, tokens, workers))
}

#[test]
fn the_replacement_starts_when_the_last_holder_of_the_old_device_lets_go() {
    // The old device, the app's reference gone (`retire_lost`), and two windows' renders.
    let old = Rc::new(7u32);
    let weak = Rc::downgrade(&old);
    let second = old.clone();
    // The `Shared`'s own token count: one while it lives.
    let count = Arc::new(());
    let tokens = Arc::downgrade(&count);
    let s = State::new(Warm::Idle);
    assert_eq!(s.begin(loss_of(&weak, &tokens, 0)), Rebuild::Held(2));
    drop(old);
    assert_eq!(s.begin(loss_of(&weak, &tokens, 0)), Rebuild::Held(1));
    drop(second);
    drop(count);
    assert_eq!(count_holders(&weak, &tokens, 0), 0);
    assert_eq!(s.begin(loss_of(&weak, &tokens, 0)), Rebuild::Started);
}

#[test]
fn a_handle_copy_of_a_source_keeps_the_loss_pending_until_it_is_dropped() {
    let old = Rc::new(7u32);
    let weak = Rc::downgrade(&old);
    let count = Arc::new(());
    let tokens = Arc::downgrade(&count);
    // A `GpuHandles` copy in a `mirror-stop` thread, and one in a cancelled `mirror-start` thread.
    let in_stop = HolderToken::new(count.clone(), || {});
    let in_start = in_stop.clone();
    let s = State::new(Warm::Idle);
    // The windows' renders are gone and so is the `Shared` itself: only the copies hold the device.
    drop(old);
    drop(count);
    assert_eq!(count_holders(&weak, &tokens, 0), 2);
    assert_eq!(s.begin(loss_of(&weak, &tokens, 0)), Rebuild::Held(2));
    drop(in_stop);
    assert_eq!(s.begin(loss_of(&weak, &tokens, 0)), Rebuild::Held(1));
    drop(in_start);
    assert_eq!(s.begin(loss_of(&weak, &tokens, 0)), Rebuild::Started);
}

#[test]
fn a_source_thread_that_still_runs_keeps_the_loss_pending() {
    let old = Rc::new(7u32);
    let weak = Rc::downgrade(&old);
    let count = Arc::new(());
    let tokens = Arc::downgrade(&count);
    drop(old);
    drop(count);
    // The capture session's end holds ring textures the handles do not show.
    assert_eq!(count_holders(&weak, &tokens, 1), 1);
    let s = State::new(Warm::Idle);
    assert_eq!(s.begin(loss_of(&weak, &tokens, 1)), Rebuild::Held(1));
    assert_eq!(s.begin(loss_of(&weak, &tokens, 0)), Rebuild::Started);
}

#[test]
fn a_device_that_could_not_be_installed_during_a_loss_goes_into_the_slot_as_a_failure() {
    // The slot was `Idle` after `take`, the loss still pending: nothing would ever start a worker or wake the app.
    let slot: Mutex<Warm<u32>> = Mutex::new(Warm::Idle);
    let retries = AtomicU8::new(1);
    assert!(fail_install(&slot, "no surface"));
    assert!(has_failed(&slot), "the windows do not wait for a worker");
    assert_eq!(failure(&slot, &retries), WarmFailure::Retried);
    assert!(is_running(&slot));
    // The retry fails the same way: the second failure ends the wait (the app restarts, `replacing`).
    assert!(fail_install(&slot, "no surface"));
    assert_eq!(failure(&slot, &retries), WarmFailure::Failed);
    // An abandoned slot (the UI is leaving) takes nothing.
    let gone: Mutex<Warm<u32>> = Mutex::new(Warm::Abandoned);
    assert!(!fail_install(&gone, "no surface"));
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
// The order of the app, with its own functions: the device's watch flags it lost, it leaves `CURRENT`, the windows drop
// their renders, and only when the last holder is gone (a render, a `GpuHandles` copy of a source) does
// `rebuild_lost_device` start the worker, which makes the new device (judged against the old adapter). D3D12 gives one
// device per adapter to a process, so one made while something still holds the removed one is not on that adapter (the
// software one, or none).
#[test]
#[ignore = "removes the process's D3D12 device: run alone"]
fn a_removed_device_is_flagged_by_its_watch_and_replaced_only_after_the_last_holder_let_go() {
    let Ok(device) = LayerDevice::headless("dbb-shell-removal-test") else {
        return;
    };
    let shared = Rc::new(build_shared(device));
    CURRENT.with(|c| *c.borrow_mut() = Some(shared.clone()));
    let old_luid = shared.luid;
    let render = shared; // what a window's render holds
    let handles = GpuHandles {
        device: render.device.gpu.device.clone(),
        token: Some(render.token()),
    }; // what a source's `mirror-stop` thread carries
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
    assert_eq!(loss.holders, 2, "the render of a window and a handle copy");
    CURRENT.with(|c| assert!(c.borrow().is_none(), "nothing takes the lost device again"));

    // A window that draws now (`acquire`): it waits, and nothing starts a worker that would only fail.
    let waiting = current_or_wait();
    assert!(
        waiting.is_err(),
        "the windows wait while the old device is held"
    );
    assert!(warming());
    assert!(!rebuild_lost_device(false));
    assert!(
        !warm_running(),
        "no worker while the render holds the device"
    );

    // The failure the order prevents: D3D12 refuses a second device for the adapter while the removed one is
    // referenced, and wgpu then falls back to another adapter (the software one) or fails.
    if let Ok(second) = LayerDevice::headless("dbb-shell-removal-test") {
        assert_ne!(
            dbb_win::gpu_pick::wgpu_luid(&second.adapter),
            old_luid,
            "the removed device's adapter cannot make a new device while the old one is referenced"
        );
    }

    drop(render);
    let loss = pending_loss().expect("lost until a new device is installed");
    assert_eq!(loss.holders, 1, "the handle copy of a source thread");
    assert!(!rebuild_lost_device(false));
    assert!(
        !warm_running(),
        "a GpuHandles copy keeps the old device: nothing starts"
    );
    assert!(current_or_wait().is_err());

    drop(handles);
    let loss = pending_loss().expect("lost until a new device is installed");
    assert_eq!(loss.holders, 0);
    assert!(rebuild_lost_device(false), "the last holder let go");
    assert!(warm_running());
    // The production worker: waits for the driver, makes the device, and refuses one off the old adapter.
    let limit = Instant::now() + Duration::from_secs(30);
    while warm_running() && Instant::now() < limit {
        std::thread::sleep(Duration::from_millis(20));
    }
    let made = take(&WARM).expect("the worker made a device on the old adapter");
    assert_eq!(made.luid, old_luid, "on the same adapter again");
    assert!(!made.is_lost(), "the replacement is a fresh device");
    recovered();
    assert!(pending_loss().is_none(), "installed: the loss is over");
}
