//! The removal watch on a headless device of our own: a removal tells it once, a healthy device tells nobody, and a
//! dropped watch leaves its fence complete (the event is free to close). Skipped when there is no DX12 adapter.

use std::sync::{mpsc, Mutex, MutexGuard};
use std::time::Duration;

use dbb_glass::Gpu;

use super::*;

/// D3D12 gives every D3D12CreateDevice of an adapter in one process the same device: a removal reaches every test's
/// device, so the tests that use one run one after the other.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn gpu() -> Option<(MutexGuard<'static, ()>, Gpu)> {
    let turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    Gpu::new(wgpu::Backends::DX12).ok().map(|g| (turn, g))
}

#[test]
fn the_reason_text_names_the_codes_a_reset_gives() {
    assert_eq!(
        reason_text(DXGI_ERROR_DEVICE_HUNG),
        "DXGI_ERROR_DEVICE_HUNG (0x887A0006)"
    );
    assert_eq!(
        reason_text(DXGI_ERROR_DEVICE_REMOVED),
        "DXGI_ERROR_DEVICE_REMOVED (0x887A0005)"
    );
    assert_eq!(
        reason_text(DXGI_ERROR_DEVICE_RESET),
        "DXGI_ERROR_DEVICE_RESET (0x887A0007)"
    );
    assert_eq!(
        reason_text(HRESULT(0x8000_4005_u32 as i32)),
        "unknown (0x80004005)"
    );
}

// Ignored by default: the removal reaches the one D3D12 device of the test process, which the other GPU tests of this
// crate may be using at the same time. Run it alone: `cargo test -p dbb-win gpu_watch -- --ignored`.
#[test]
#[ignore = "removes the process's D3D12 device: run alone"]
fn a_removed_device_tells_the_watch_once_with_its_reason() {
    let Some((_turn, gpu)) = gpu() else { return };
    let (tx, rx) = mpsc::channel();
    let watch = watch_removal(&gpu.device, move |reason| {
        let _ = tx.send(reason.to_owned());
    })
    .expect("watch");
    assert!(!is_removed(&gpu.device));
    simulate_removal(&gpu.device).expect("remove");
    let reason = rx.recv_timeout(Duration::from_secs(5)).expect("told");
    assert!(is_removed(&gpu.device));
    assert!(reason.starts_with("DXGI_ERROR_"), "{reason}");
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "told once"
    );
    drop(watch);
}

#[test]
fn a_healthy_device_tells_nobody_and_a_dropped_watch_completes_its_fence() {
    let Some((_turn, gpu)) = gpu() else { return };
    let (tx, rx) = mpsc::channel();
    let watch = watch_removal(&gpu.device, move |reason| {
        let _ = tx.send(reason.to_owned());
    })
    .expect("watch");
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "nothing happens while the device lives"
    );
    let fence = watch.fence.get().clone();
    // SAFETY: a plain call on a live fence.
    assert_ne!(unsafe { fence.GetCompletedValue() }, u64::MAX);
    drop(watch);
    // SAFETY: as above.
    assert_eq!(
        unsafe { fence.GetCompletedValue() },
        u64::MAX,
        "the drop completed the registered event's fence"
    );
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "a dropped watch tells nobody"
    );
}
