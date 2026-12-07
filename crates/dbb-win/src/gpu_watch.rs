//! The removal watch of the glass device: hears of a driver reset (TDR) the moment it happens, with nothing running
//! while the device lives.
//!
//! wgpu only learns that its DX12 device is gone when one of its own calls fails (a present, a submit). A bar that is
//! idle presents nothing, so after a reset it stays as it was, with a dead swap chain (white), until something draws.
//! A D3D12 fence that has an event registered for `u64::MAX` completes it when the device is removed (the device sets
//! every fence to that value): the event is waited for on the thread pool ([`PoolWait`]), no thread and no wake-up
//! until the removal, and then `on_removed` is told why (`GetDeviceRemovedReason`).
//!
//! The registration cannot be taken back, and a fence that signals a closed event handle may hit another object's: the
//! watch is dropped by signalling the fence itself (a CPU `Signal(u64::MAX)`), which completes the event, so the pool's
//! wait can close it ([`PoolWait::fenced`]).

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use windows::{
    core::{Interface, HRESULT},
    Win32::Graphics::{
        Direct3D12::{ID3D12Device, ID3D12Device5, ID3D12Fence, D3D12_FENCE_FLAG_NONE},
        Dxgi::{
            DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
            DXGI_ERROR_DRIVER_INTERNAL_ERROR, DXGI_ERROR_INVALID_CALL,
        },
    },
};

use crate::backdrop::gate::PoolWait;

#[cfg(test)]
mod tests;

/// A D3D12 object: free-threaded, so it may be used from the pool's threads.
struct Free<T>(T);

impl<T> Free<T> {
    /// A method, not the field: a closure that named `.0` would capture the field alone, which is not `Send`.
    fn get(&self) -> &T {
        &self.0
    }
}

// SAFETY: D3D12 devices and fences are free-threaded (any thread may call them). Only these two types: another COM
// object may not be.
unsafe impl Send for Free<ID3D12Device> {}
// SAFETY: as above.
unsafe impl Sync for Free<ID3D12Device> {}
// SAFETY: as above.
unsafe impl Send for Free<ID3D12Fence> {}
// SAFETY: as above.
unsafe impl Sync for Free<ID3D12Fence> {}

/// The watch on one device; dropping it ends the watch (and releases what it holds of the device).
pub struct RemovalWatch {
    device: Free<ID3D12Device>,
    fence: Free<ID3D12Fence>,
    /// Set first when the watch is dropped: a callback that is already running tells nobody.
    dropping: Arc<AtomicBool>,
    /// Dropped after `drop` signalled the fence (field order).
    _wait: PoolWait,
}

/// wgpu's `ID3D12Device` as a new COM reference.
fn d3d12_device(device: &wgpu::Device) -> Result<ID3D12Device, String> {
    // SAFETY: `as_hal` hands out the live hal device behind a guard; the COM pointer is cloned out of it and the guard
    // is not kept.
    let hal = unsafe { device.as_hal::<wgpu::hal::api::Dx12>() }
        .ok_or("the glass device is not a DX12 device")?;
    Ok(hal.raw_device().clone())
}

/// What the HRESULT of a removed device says, for the log.
pub fn reason_text(hr: HRESULT) -> String {
    let name = if hr == DXGI_ERROR_DEVICE_HUNG {
        "DXGI_ERROR_DEVICE_HUNG"
    } else if hr == DXGI_ERROR_DEVICE_REMOVED {
        "DXGI_ERROR_DEVICE_REMOVED"
    } else if hr == DXGI_ERROR_DEVICE_RESET {
        "DXGI_ERROR_DEVICE_RESET"
    } else if hr == DXGI_ERROR_DRIVER_INTERNAL_ERROR {
        "DXGI_ERROR_DRIVER_INTERNAL_ERROR"
    } else if hr == DXGI_ERROR_INVALID_CALL {
        "DXGI_ERROR_INVALID_CALL"
    } else {
        "unknown"
    };
    format!("{name} (0x{:08X})", hr.0 as u32)
}

/// Starts watching `device`: `on_removed(reason)` runs once, on a pool thread, when the driver removes or resets it.
/// `Err` says why the watch could not be made (the device is then found removed only when a call on it fails).
pub fn watch_removal(
    device: &wgpu::Device,
    on_removed: impl Fn(&str) + Send + Sync + 'static,
) -> Result<RemovalWatch, String> {
    let d3d = d3d12_device(device)?;
    // SAFETY: plain calls on a live device.
    let fence: ID3D12Fence = unsafe { d3d.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|e| format!("CreateFence: {e}"))?;
    let dropping = Arc::new(AtomicBool::new(false));
    let told = Free(d3d.clone());
    let flag = dropping.clone();
    let probe = Free(fence.clone());
    let wait = PoolWait::fenced(
        move || {
            if flag.load(Ordering::Acquire) {
                return;
            }
            // SAFETY: a plain call on a device kept alive by this closure.
            if let Err(e) = unsafe { told.get().GetDeviceRemovedReason() } {
                on_removed(&reason_text(e.code()));
            }
        },
        // SAFETY: a plain call on a live fence.
        move || unsafe { probe.get().GetCompletedValue() },
    )
    .map_err(|e| e.to_string())?;
    let armed = wait.handle().arm_for(u64::MAX, |event| {
        // SAFETY: the event lives with `wait`, which the watch keeps until the fence has completed it.
        unsafe { fence.SetEventOnCompletion(u64::MAX, event) }.is_ok()
    });
    if !armed {
        return Err("SetEventOnCompletion refused the removal event".into());
    }
    Ok(RemovalWatch {
        device: Free(d3d),
        fence: Free(fence),
        dropping,
        _wait: wait,
    })
}

/// Whether the driver removed or reset `device` (`GetDeviceRemovedReason` fails). `false` for a device that is not DX12.
pub fn is_removed(device: &wgpu::Device) -> bool {
    d3d12_device(device).is_ok_and(|d3d| {
        // SAFETY: a plain call on a live device.
        unsafe { d3d.GetDeviceRemovedReason() }.is_err()
    })
}

impl Drop for RemovalWatch {
    fn drop(&mut self) {
        self.dropping.store(true, Ordering::Release);
        // Completes the registered event now, so the pool can close it (see the module docs). A removed device has every
        // fence at the value already, and a call on it is left alone (it crashed in the driver once). The device may be
        // removed between the check and the signal: the signal then fails (the fence is at the value already) and its
        // result is dropped; the pool's closer sees the fence at the value and closes the event.
        // SAFETY: plain calls on a live device and fence.
        if unsafe { self.device.get().GetDeviceRemovedReason() }.is_ok() {
            if let Err(e) = unsafe { self.fence.get().Signal(u64::MAX) } {
                log::debug!("GPU removal watch: the fence signal failed ({e}): the device went away meanwhile");
            }
        }
    }
}

/// Removes `device` the way a driver reset does (`ID3D12Device5::RemoveDevice`): every call on it fails from now on.
/// For the development flag and the tests of the recovery, on a device of our own only.
pub fn simulate_removal(device: &wgpu::Device) -> Result<(), String> {
    let d3d5: ID3D12Device5 = d3d12_device(device)?
        .cast()
        .map_err(|e| format!("ID3D12Device5: {e}"))?;
    // SAFETY: a plain call; the caller owns the device and accepts that it is gone.
    unsafe { d3d5.RemoveDevice() };
    Ok(())
}
