//! The removal watch of a capture device: the holder that is told, the handle with its watch, the registered event.

use std::sync::{atomic::Ordering, Arc};

use windows::{core::Interface, Win32::Graphics::Direct3D11::ID3D11Device4};

use super::{
    device_removed,
    registry::{Handle, Notify},
    removal_reason, LENT,
};
use crate::backdrop::{
    capture::{lock, D3d},
    gate::PoolWait,
    source::{SourceCounters, Wake},
};

/// The mirror that holds a device: told when the driver removes it. Its `SourceCounters` get the flag and its owner a
/// wake-up, which shows option B and restarts the mirror on a new device.
#[derive(Clone)]
pub struct Removal {
    counters: Arc<SourceCounters>,
    wake: Wake,
}

impl Removal {
    /// The holder with these counters and this wake-up.
    pub fn new(counters: Arc<SourceCounters>, wake: Wake) -> Self {
        Self { counters, wake }
    }
}

impl Notify for Removal {
    fn device_removed(&self, reason: i32) {
        self.counters
            .removed_reason
            .store(reason, Ordering::Release);
        self.counters.device_removed.store(true, Ordering::Release);
        self.wake.call();
    }
}

/// A shared handle to a capture device and, once it is registered, the watch that hears of its removal. SAFETY of
/// `Send`: the device is created multithread protected.
#[derive(Clone)]
pub(super) struct Handle3d {
    pub(super) d3d: D3d,
    /// Ends with the last handle to the device (the registry's, once the last holder let go).
    pub(super) _watch: Option<Arc<RemovedWatch>>,
}

// SAFETY: see above.
unsafe impl Send for Handle3d {}

impl Handle3d {
    /// A handle that only identifies the device (no watch).
    pub(super) fn plain(d3d: D3d) -> Self {
        Self { d3d, _watch: None }
    }

    /// A handle with a watch on the device's removal.
    pub(super) fn watched(d3d: D3d) -> Self {
        let watch = RemovedWatch::new(&d3d).map(Arc::new);
        Self { d3d, _watch: watch }
    }

    fn raw(&self) -> isize {
        self.d3d.device.as_raw() as isize
    }
}

impl Handle for Handle3d {
    fn same(&self, other: &Self) -> bool {
        self.raw() == other.raw()
    }

    fn removed(&self) -> bool {
        device_removed(&self.d3d)
    }

    fn removed_reason(&self) -> i32 {
        removal_reason(&self.d3d)
    }
}

/// `RegisterDeviceRemovedEvent` on a device: the event is waited for on the thread pool, which tells the holders of the
/// device. Nothing runs and nothing waits while the device lives.
pub(super) struct RemovedWatch {
    device: ID3D11Device4,
    cookie: u32,
    /// Dropped after `drop` unregistered the event.
    _wait: PoolWait,
}

impl RemovedWatch {
    /// `None` when the device cannot report its removal (an old Windows) or the wait cannot be made: the device is then
    /// found removed only when it is lent or parked again.
    fn new(d3d: &D3d) -> Option<Self> {
        let device: ID3D11Device4 = d3d.device.cast().ok()?;
        let raw = d3d.device.as_raw() as isize;
        let told = Reader(device.clone());
        let wait = PoolWait::new(move || {
            // SAFETY: a plain call on a device that this closure keeps alive.
            let reason =
                unsafe { told.0.GetDeviceRemovedReason() }.map_or_else(|e| e.code().0, |()| 0);
            tell_holders(raw, reason);
        })
        .map_err(|e| log::debug!("device pool: no wait for a device removal: {e}"))
        .ok()?;
        let event = wait.handle().arm()?;
        // SAFETY: a plain call on a live device; the event lives with `wait`, which is dropped after the unregister.
        let cookie = unsafe { device.RegisterDeviceRemovedEvent(event) }
            .map_err(|e| log::debug!("device pool: RegisterDeviceRemovedEvent: {e}"))
            .ok()?;
        Some(Self {
            device,
            cookie,
            _wait: wait,
        })
    }
}

impl Drop for RemovedWatch {
    fn drop(&mut self) {
        // SAFETY: the cookie was returned by this device's `RegisterDeviceRemovedEvent` and is unregistered once.
        unsafe { self.device.UnregisterDeviceRemoved(self.cookie) };
    }
}

// SAFETY: the device is created multithread protected; the wait is `Send + Sync`.
unsafe impl Send for RemovedWatch {}
// SAFETY: as above.
unsafe impl Sync for RemovedWatch {}

/// The device that the wait's callback asks for the reason it was removed.
struct Reader(ID3D11Device4);

// SAFETY: the device is created multithread protected.
unsafe impl Send for Reader {}
// SAFETY: as above.
unsafe impl Sync for Reader {}

/// The device `raw` was removed, for `reason` (a pool thread): its holders are flagged and woken.
fn tell_holders(raw: isize, reason: i32) {
    let holders = lock(&LENT).holders_of(|h| h.raw() == raw);
    for holder in holders {
        holder.device_removed(reason);
    }
}
