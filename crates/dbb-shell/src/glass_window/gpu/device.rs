//! The shared device: its lost flag, the display-change check, and the release at shutdown.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::{
    atomic::{fence, AtomicBool, Ordering},
    Arc, Mutex,
};

use dbb_glass::{wgpu, LayerPipelines};
use dbb_win::{
    backdrop::{holders::HolderToken, OneShot},
    comp::OverlayTarget,
    gpu_watch::RemovalWatch,
    surface::{LayerDevice, PresentRequest, WindowSurface},
};

use super::warm::{Warm, WARM};

/// The device and what is built on it once.
pub struct Shared {
    /// Hears of a driver reset while nothing draws (`None` when the device cannot be watched). First: it is dropped
    /// (fields drop in order) before the device it watches.
    _removal: Option<RemovalWatch>,
    pub(super) device: LayerDevice,
    pub(super) pipelines: LayerPipelines,
    lost: Arc<AtomicBool>,
    /// The LUID of the device's adapter (`None` when it cannot be read).
    pub(super) luid: Option<i64>,
    /// The device runs on a software adapter (WARP).
    pub(super) software: bool,
    /// One count per [`GpuHandles`](dbb_win::backdrop::GpuHandles) copy a source carries ([`Shared::token`]), plus this
    /// one: the lost state counts the copies after the app let go of the device.
    holders: Arc<()>,
}

/// Flags the device lost; the first call logs it and wakes the app (`WM_APP_SYSTEM`), which has every window drop its
/// render and a worker build a new device. `place` says which layer noticed, `reason` what that layer reported. `true`
/// for the first call.
fn flag_removed(lost: &AtomicBool, place: &str, reason: &str) -> bool {
    if lost.swap(true, Ordering::AcqRel) {
        return false;
    }
    log::warn!("GPU device removed ({place}, reason {reason}): rebuilding");
    crate::memtrace::clear_device();
    crate::msgs::post_system();
    true
}

/// What the display-change check needs to know about the device the windows draw on.
pub(super) struct Active {
    pub(super) luid: Option<i64>,
    pub(super) lost: Arc<AtomicBool>,
    /// The adapter the check last switched to: when the device is still not on it after the rebuild (wgpu cannot use that
    /// adapter) the same pick is not tried again.
    pub(super) tried: Option<i64>,
}

impl Active {
    /// The display now picks `picked`: flags the device lost so that the windows build a new one, when that is another
    /// adapter than the device's and one not tried yet. `true` when it did.
    pub(super) fn on_pick(&mut self, picked: Option<i64>) -> bool {
        if !dbb_win::gpu_pick::should_switch(self.luid, picked) || self.tried == picked {
            return false;
        }
        self.tried = picked;
        self.lost.store(true, Ordering::Release);
        true
    }
}

/// The device of the windows, for the check that runs on a pool thread (`CURRENT` is the UI thread's).
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
/// The one-shot timer that debounces `WM_DISPLAYCHANGE` bursts; made at the first display change.
static DISPLAY_CHECK: Mutex<Option<OneShot>> = Mutex::new(None);
/// The quiet time after the last display change before the adapter is picked again.
const DISPLAY_CHECK_DELAY_100NS: i64 = 10_000_000;

/// Tells the check which device the windows now use (keeping what it already tried).
pub(super) fn track(shared: &Shared) {
    if let Ok(mut a) = ACTIVE.lock() {
        let tried = a.take().and_then(|a| a.tried);
        *a = Some(Active {
            luid: shared.luid,
            lost: shared.lost.clone(),
            tried,
        });
    }
}

/// `WM_DISPLAYCHANGE` (the UI thread): monitors came or went, so another adapter may drive them now. After a quiet second
/// a pool thread picks the adapter again ([`dbb_win::gpu_pick::display_adapter_luid`]; DXGI enumeration may wake a
/// discrete card, so never here), and a pick that is not the device's adapter makes the device be built again like after
/// a lost device. Nothing runs while the display stays as it is; a change before the first device exists changes nothing.
pub fn display_changed() {
    if !ACTIVE.lock().is_ok_and(|a| a.is_some()) {
        return;
    }
    let Ok(mut check) = DISPLAY_CHECK.lock() else {
        return;
    };
    if check.is_none() {
        match OneShot::new(recheck_adapter) {
            Ok(timer) => *check = Some(timer),
            Err(e) => {
                log::warn!("display change: no timer for the adapter check: {e}");
                return;
            }
        }
    }
    if let Some(timer) = check.as_ref() {
        timer.handle().arm(DISPLAY_CHECK_DELAY_100NS);
    }
}

/// The timer's callback (a pool thread).
fn recheck_adapter() {
    let picked = dbb_win::gpu_pick::display_adapter_luid();
    let switch = ACTIVE
        .lock()
        .ok()
        .and_then(|mut a| a.as_mut().map(|a| (a.luid, a.on_pick(picked))));
    if let Some((current, true)) = switch {
        log::warn!("display change: the monitors are now on adapter {picked:?}, the device is on {current:?}: building the device again");
        crate::memtrace::clear_device();
        crate::msgs::post_system();
    }
}

impl Shared {
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// Flags the device as lost (a surface that stays `Lost` after a reconfigure) and asks the app to redraw.
    pub(super) fn mark_lost(&self, why: &str) {
        flag_removed(&self.lost, "present", why);
    }

    /// The driver removed or reset the device (`GetDeviceRemovedReason` fails), as against one that is only replaced
    /// because the display moved to another adapter.
    pub(super) fn removed(&self) -> bool {
        dbb_win::gpu_watch::is_removed(&self.device.gpu.device)
    }

    /// A holder of this device for a [`GpuHandles`](dbb_win::backdrop::GpuHandles) copy: counted until it is dropped, and
    /// its drop wakes a replacement that waits for it.
    pub(super) fn token(&self) -> HolderToken {
        HolderToken::new(self.holders.clone(), super::replace::holder_gone)
    }

    /// Removes this device the way a driver reset does (`--simulate-removal`, tests): the watch hears of it.
    pub(super) fn simulate_removal(&self) -> Result<(), String> {
        dbb_win::gpu_watch::simulate_removal(&self.device.gpu.device)
    }
}

/// What the replacement of a lost device must look like: the adapter the old one ran on. A replacement that is not on it
/// when the old adapter is still there, or one on the software adapter when the old one was hardware, is D3D12's
/// fallback while the removed device is still referenced, not a recovery.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Expect {
    /// The old device's adapter (`None` when it could not be read).
    pub(super) luid: Option<i64>,
    /// The old device ran on a software adapter (so a software one is no step down).
    pub(super) software: bool,
    /// The driver removed the old device: its adapter must come back. A display that moved to another adapter has
    /// another LUID on purpose.
    pub(super) removed: bool,
}

/// What DXGI lists now, for [`Expect::rejects`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Listing {
    /// The LUIDs of the adapters DXGI lists.
    pub(super) luids: Vec<i64>,
    /// DXGI lists at least one hardware adapter.
    pub(super) hardware: bool,
    /// The adapter that drives the display now ([`dbb_win::gpu_pick::display_adapter_luid`]).
    pub(super) display: Option<i64>,
}

impl Expect {
    /// Why a new device (on adapter `new_luid`, `new_software` when that is a software one) must not be taken, or `None`
    /// to take it. `listing` reads DXGI; it runs at most once, and only when the answer depends on it.
    ///
    /// - A software adapter after a hardware one is refused while the old adapter is still listed or any hardware adapter
    ///   is: that is D3D12's fallback for a removed device that is still referenced. When no hardware adapter is listed
    ///   (a driver that does not come back, a remote session) it is the only device there is, and a restart would take it
    ///   too.
    /// - Another LUID than the removed device's is refused while DXGI still lists the old adapter, unless it is the
    ///   adapter that drives the display now.
    pub(super) fn rejects(
        &self,
        new_luid: Option<i64>,
        new_software: bool,
        listing: impl FnOnce() -> Listing,
    ) -> Option<&'static str> {
        let software_after_hardware = new_software && !self.software;
        let other_luid = match (self.removed, self.luid, new_luid) {
            (true, Some(old), Some(new)) if old != new => Some((old, new)),
            _ => None,
        };
        if !software_after_hardware && other_luid.is_none() {
            return None;
        }
        let listing = listing();
        let old_listed = self.luid.is_some_and(|old| listing.luids.contains(&old));
        if software_after_hardware {
            return (old_listed || listing.hardware)
                .then_some("a software adapter replaces a hardware one");
        }
        let (_, new) = other_luid?;
        (old_listed && listing.display != Some(new)).then_some(
            "another adapter than the lost device's, which DXGI still lists and which does not drive the display",
        )
    }
}

/// A device that was lost and not replaced yet. D3D12 gives one device per adapter to a process, and creating another
/// for that adapter fails while a removed one is still referenced: the replacement waits until `old` has no holder left.
pub(super) struct Lost {
    old: Weak<Shared>,
    /// The copies of the handles a source carries ([`Shared::token`]).
    tokens: std::sync::Weak<()>,
    expect: Expect,
}

/// What the replacement of a lost device needs to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Loss {
    /// Everything that still holds the old device: renders (windows), handle copies of sources and the threads that end
    /// their sessions.
    pub(super) holders: usize,
    pub(super) expect: Expect,
}

/// How many holders the old device has: `renders` strong references to the `Shared` itself, `tokens` strong references
/// to its token count (one of them is the `Shared`'s own while it lives), `workers` source threads running.
pub(super) fn count_holders<T>(
    old: &Weak<T>,
    tokens: &std::sync::Weak<()>,
    workers: usize,
) -> usize {
    // Pairs with the fence in `replace::holder_gone`: the app sets `WAITING` (`watch_holders`), then counts; a holder
    // decrements, then reads `WAITING`. With both fences either the count sees the decrement or the holder sees the flag
    // (a store followed by a load on another variable is not ordered by acquire/release alone).
    fence(Ordering::SeqCst);
    let renders = old.strong_count();
    renders
        + tokens
            .strong_count()
            .saturating_sub(usize::from(renders > 0))
        + workers
}

impl Lost {
    fn loss(&self) -> Loss {
        Loss {
            holders: count_holders(
                &self.old,
                &self.tokens,
                dbb_win::backdrop::holders::running_workers(),
            ),
            expect: self.expect,
        }
    }
}

thread_local! {
    /// The device of this (the UI) thread's windows. A lost one is taken out ([`retire_lost`]).
    pub(super) static CURRENT: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
    /// The lost device the windows are being moved off, until a new one is installed.
    static LOST: RefCell<Option<Lost>> = const { RefCell::new(None) };
}

/// Takes a device that was flagged lost out of `CURRENT`, so nothing takes it again, and remembers it by a weak
/// reference: our own reference goes, the windows' stay until they drop their renders.
pub(super) fn retire_lost() {
    let lost = CURRENT.with(|c| {
        let mut c = c.borrow_mut();
        if c.as_ref().is_some_and(|s| s.is_lost()) {
            c.take()
        } else {
            None
        }
    });
    if let Some(shared) = lost {
        let removed = shared.removed();
        LOST.with(|l| {
            *l.borrow_mut() = Some(Lost {
                old: Rc::downgrade(&shared),
                tokens: Arc::downgrade(&shared.holders),
                expect: Expect {
                    luid: shared.luid,
                    software: shared.software,
                    removed,
                },
            })
        });
    }
}

/// The lost device (if any) and who holds it, after [`retire_lost`].
pub(super) fn pending_loss() -> Option<Loss> {
    retire_lost();
    LOST.with(|l| l.borrow().as_ref().map(Lost::loss))
}

/// The new device is in place: the loss is over.
pub(super) fn recovered() {
    LOST.with(|l| l.borrow_mut().take());
    super::replace::loss_over();
}

/// A lost device waits for its replacement (flagged, or taken out already), without a peek that changes anything.
pub(super) fn loss_pending() -> bool {
    LOST.with(|l| l.borrow().is_some())
        || CURRENT.with(|c| c.borrow().as_ref().is_some_and(|s| s.is_lost()))
}

/// Drops the shared device (at shutdown, after the windows are gone).
pub fn release() {
    CURRENT.with(|c| c.borrow_mut().take());
    recovered();
    // A pick still to come finds no device and does nothing (the timer stays: waiting for a callback here could take as
    // long as a DXGI enumeration).
    if let Ok(mut a) = ACTIVE.lock() {
        *a = None;
    }
    if let Some(timer) = DISPLAY_CHECK
        .lock()
        .ok()
        .as_ref()
        .and_then(|c| c.as_ref().map(OneShot::handle))
    {
        timer.disarm();
    }
    // A worker still running (or a result nobody took) must not outlive the shutdown holding a device.
    if let Ok(mut w) = WARM.lock() {
        *w = Warm::Abandoned;
    }
    crate::memtrace::clear_device();
}

/// True while a lost shared device is not replaced yet: the app has every window drop its render and makes a new device.
pub fn device_lost() -> bool {
    loss_pending()
}

/// `--simulate-removal`: removes the shared device as a driver reset does. The device watch tells the app, which then
/// rebuilds like after a real reset. `Err` when there is no device yet.
pub fn simulate_removal() -> Result<(), String> {
    CURRENT.with(|c| match c.borrow().as_ref() {
        Some(shared) => shared.simulate_removal(),
        None => Err("no GPU device yet".into()),
    })
}

/// The device with its lost flag and its pipelines.
pub(super) fn build_shared(device: LayerDevice) -> Shared {
    let gpu = &device.gpu;
    // The device is told to the memory trace when a window takes it (`acquire`, `new_shared`), not here: this runs on
    // the worker too, whose device may be dropped unused.
    crate::memtrace::snap("after the device");
    let lost = Arc::new(AtomicBool::new(false));
    let flag = lost.clone();
    gpu.device.set_device_lost_callback(move |reason, message| {
        // Dropping the device on purpose reports `Destroyed`; only real losses matter.
        if matches!(reason, wgpu::DeviceLostReason::Destroyed) {
            return;
        }
        flag_removed(&flag, "wgpu callback", &format!("{reason:?}: {message}"));
    });
    // wgpu hears of a removal only when one of its own calls fails, and an idle bar makes none: the driver's own event
    // tells at once (nothing runs while the device lives).
    let flag = lost.clone();
    let removal = dbb_win::gpu_watch::watch_removal(&gpu.device, move |reason| {
        flag_removed(&flag, "device watch", reason);
    })
    .map_err(|e| log::warn!("GPU removal watch: {e}; a reset is found when a present fails"))
    .ok();
    // dbb-glass prints uncaptured errors to stderr (the tools want that); the shell has no console: the log gets each
    // distinct message once.
    let seen = ErrorsOnce::default();
    gpu.device
        .on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            let message = error.to_string();
            if seen.first_time(&message) {
                log::error!("wgpu validation/device error: {message}");
            }
        }));
    log::info!("glass GPU: {} ({:?})", gpu.info.name, gpu.info.backend);
    let pipelines = crate::trace::timed("LayerPipelines::new", || {
        LayerPipelines::new(&gpu.device, &gpu.queue)
    });
    crate::memtrace::snap("after the pipelines");
    let luid = dbb_win::gpu_pick::wgpu_luid(&device.adapter);
    let software = is_software(&device);
    Shared {
        device,
        pipelines,
        lost,
        luid,
        software,
        holders: Arc::new(()),
        _removal: removal,
    }
}

/// The device's adapter is a software one (WARP).
pub(super) fn is_software(device: &LayerDevice) -> bool {
    device.gpu.info.device_type == wgpu::DeviceType::Cpu
}

/// The device made from the first window's visual, on the calling thread: the way after a lost device, and when the
/// warm-up failed.
pub(super) fn new_shared(
    overlay: &OverlayTarget,
    size: [u32; 2],
) -> Result<(Rc<Shared>, WindowSurface), String> {
    let (device, surface, choice) =
        crate::trace::timed("GPU instance + adapter + device + first surface", || {
            LayerDevice::from_visual(overlay, size, "dbb-shell", PresentRequest::AutoVsync)
        })?;
    log::info!("glass GPU: present mode {:?}", choice.used);
    crate::memtrace::note_device(&device.gpu.device);
    Ok((Rc::new(build_shared(device)), surface))
}

/// Remembers the messages already logged: a driver that fails every frame says it once.
#[derive(Default)]
pub(super) struct ErrorsOnce(Mutex<std::collections::HashSet<String>>);

impl ErrorsOnce {
    /// More distinct messages than this are not remembered (and so all logged): they are not one repeated error.
    const LIMIT: usize = 64;

    pub(super) fn first_time(&self, message: &str) -> bool {
        let Ok(mut seen) = self.0.lock() else {
            return true;
        };
        if seen.contains(message) {
            return false;
        }
        if seen.len() < Self::LIMIT {
            seen.insert(message.to_owned());
        }
        true
    }
}
