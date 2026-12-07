//! The replacement of a lost device: what it must look like, the wake-ups of a replacement that waits, and the flags that
//! last for one loss (docs/shell-design.md 5.7).

use std::sync::{
    atomic::{fence, AtomicBool, Ordering},
    Mutex,
};

use dbb_win::surface::LayerDevice;

use super::device::{is_software, loss_pending, Expect, Listing};
use super::warm::{is_idle, store, warming, Warm, WARM};

/// How long a replacement that waits for holders of the old device waits before the app looks again. The holders that
/// post a message (handle copies, source threads) wake it earlier; this covers the ones that do not.
pub const REPLACE_RETRY_MS: u32 = 200;

/// What the replacement in progress must look like (`None` when no device is being replaced).
static EXPECT: Mutex<Option<Expect>> = Mutex::new(None);
/// A replacement waits for holders of the old device: the next one that lets go posts `WM_APP_SYSTEM`.
static WAITING: AtomicBool = AtomicBool::new(false);
/// The wait for holders was logged for this loss.
static HELD_LOGGED: AtomicBool = AtomicBool::new(false);
/// The warm-up deadlines were armed for this loss.
static DEADLINE_ARMED: AtomicBool = AtomicBool::new(false);

/// The replacement starts: its device is judged against `expect`.
pub(super) fn begin(expect: Expect) {
    if let Ok(mut e) = EXPECT.lock() {
        *e = Some(expect);
    }
}

pub(super) fn expected() -> Option<Expect> {
    EXPECT.lock().ok().and_then(|e| *e)
}

/// The app looks at a lost device: from here a holder that lets go posts `WM_APP_SYSTEM` (set before the holders are
/// counted, so one that lets go in between is not missed), until [`waiting`] says nobody waits.
pub(super) fn watch_holders() {
    WAITING.store(true, Ordering::SeqCst);
    // The count that follows ([`count_holders`](super::device::count_holders)) reads other variables: the fence keeps the
    // flag store ahead of those reads, so a holder that dropped its count either shows in the count or sees the flag.
    fence(Ordering::SeqCst);
}

/// Nothing waits for holders any more (the worker starts, or there is no loss to replace).
pub(super) fn stop_watching() {
    WAITING.store(false, Ordering::SeqCst);
}

/// `true` once per loss: the wait for holders is logged.
pub(super) fn first_wait_log() -> bool {
    !HELD_LOGGED.swap(true, Ordering::SeqCst)
}

/// A holder of the old device let go (a handle copy dropped, a source thread ended; any thread): wakes the app, once for
/// all that let go before it looks (`watch_holders` arms the next). Holders that let go while nothing waits (the normal
/// life of a source) post nothing.
pub(super) fn holder_gone() {
    // The holder's own decrement (a token's `Arc`, the worker count) came just before this call: the fence keeps it ahead
    // of the flag read, pairing with the one in `watch_holders`.
    fence(Ordering::SeqCst);
    if WAITING.swap(false, Ordering::SeqCst) {
        crate::msgs::post_system();
    }
}

/// The new device is installed (or the app ends): what lasted for the loss is over.
pub(super) fn loss_over() {
    if let Ok(mut e) = EXPECT.lock() {
        *e = None;
    }
    WAITING.store(false, Ordering::SeqCst);
    HELD_LOGGED.store(false, Ordering::SeqCst);
    DEADLINE_ARMED.store(false, Ordering::SeqCst);
}

/// A lost device waits for the old one to be let go of: nothing runs on the worker yet.
pub fn waiting_for_holders() -> bool {
    loss_pending() && is_idle(&WARM)
}

/// `App::on_system`, after it asked for a replacement: the warm-up deadlines are armed now. A warm-up that was not running
/// before this pass and is now (or waits for the old device) arms them; for a replacement only once per loss, so a pass
/// per holder that lets go does not push the 60 s deadline back.
pub fn warm_deadline_due(running_before: bool) -> bool {
    if !warming() || running_before {
        return false;
    }
    !loss_pending() || !DEADLINE_ARMED.swap(true, Ordering::SeqCst)
}

/// Judges an adapter against what the replacement must look like. `Err` is the reason (logged at warn): the device is
/// dropped and the retries of the warm-up run, then the app restarts, and a fresh process gets the hardware device.
fn judge(expect: &Expect, luid: Option<i64>, software: bool, name: &str) -> Result<(), String> {
    let listing = || {
        let adapters = dbb_win::gpu_pick::dxgi_adapters();
        Listing {
            luids: adapters.iter().map(|a| a.luid).collect(),
            hardware: adapters.iter().any(|a| !a.software),
            display: dbb_win::gpu_pick::display_adapter_luid(),
        }
    };
    match expect.rejects(luid, software, listing) {
        None => Ok(()),
        Some(why) => {
            log::warn!(
                "GPU replacement rejected: adapter \"{name}\" (LUID {luid:?}, software {software}): {why}; the lost device was on LUID {:?}",
                expect.luid
            );
            Err(format!("replacement rejected: {why}"))
        }
    }
}

/// The worker's device while a lost one is replaced: not taken when it is on the software adapter after a hardware one
/// (while DXGI lists the old adapter or any hardware one), or on another adapter than the removed one's while DXGI still
/// lists that and it does not drive the display.
pub(super) fn vet_device(device: LayerDevice) -> Result<LayerDevice, String> {
    let Some(expect) = expected() else {
        return Ok(device);
    };
    let luid = dbb_win::gpu_pick::wgpu_luid(&device.adapter);
    judge(&expect, luid, is_software(&device), &device.gpu.info.name)?;
    Ok(device)
}

/// The same for a device made on the UI thread while a lost one is replaced.
pub(super) fn vet_installed(luid: Option<i64>, software: bool, name: &str) -> Result<(), String> {
    match expected() {
        Some(expect) => judge(&expect, luid, software, name),
        None => Ok(()),
    }
}

/// A device that was taken from the slot could not be installed while a lost one is replaced: the failure goes into the
/// slot like a worker's, so `settle_warm_failure` counts it (a retry, then the restart) and the windows never wait for a
/// worker that does not exist (`warming` would stay true: a loss pending and an idle slot). `true` when it was stored.
pub(super) fn fail_install<T>(slot: &Mutex<Warm<T>>, why: &str) -> bool {
    let stored = store(slot, Err(why.to_owned()));
    if stored {
        crate::msgs::post_system();
    }
    stored
}
