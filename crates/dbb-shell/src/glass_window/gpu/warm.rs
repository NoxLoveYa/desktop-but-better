//! The GPU warm-up on a worker thread, its deadlines and failure handling, and `acquire`, which hands a window its device.

use std::rc::Rc;
use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    Mutex,
};

use dbb_win::{
    comp::OverlayTarget,
    surface::{LayerDevice, PresentRequest, WindowSurface},
};

use super::device::{
    build_shared, loss_pending, new_shared, pending_loss, recovered, retire_lost, track, Loss,
    Shared, CURRENT,
};
use super::replace;

/// The slot between the worker thread of [`warm_up`] and the UI thread. `T` is the finished device (a type parameter so
/// the state machine is tested without a GPU).
pub(super) enum Warm<T> {
    /// No warm-up was started, or its result was taken.
    Idle,
    Running,
    Ready(Result<T, String>),
    /// The UI is leaving (the warm-up was stuck, or the app is shutting down): a worker that finishes later drops what it
    /// made.
    Abandoned,
    /// The warm-up failed and its retries are used up: no device is made on the UI thread, the app leaves
    /// ([`warm_failed`]).
    Failed,
}

pub(super) static WARM: Mutex<Warm<Box<Shared>>> = Mutex::new(Warm::Idle);

/// How many times a failed warm-up is started again on the worker thread before the UI gives up.
const WARM_RETRIES: u8 = 1;
static WARM_RETRIES_LEFT: AtomicU8 = AtomicU8::new(WARM_RETRIES);

/// How many times the warm-up that replaces a lost device is started again: the driver may still be resetting.
const REBUILD_RETRIES: u8 = 3;
/// The wait before each such attempt, on the worker thread (never the UI thread): a device made while the driver resets
/// fails or blocks.
const REBUILD_WAIT: std::time::Duration = std::time::Duration::from_millis(750);
/// The warm-up in progress (or its start) replaces a lost device.
static REPLACING: AtomicBool = AtomicBool::new(false);
/// The replacement is for a device the driver removed: the worker waits before each attempt.
static REBUILDING: AtomicBool = AtomicBool::new(false);

/// A warm-up that runs this long is slow (`App::on_warm_deadline`): it is logged once and the windows keep waiting off
/// the UI thread. A healthy warm-up takes about 0.3 s; a cold driver cache took 17.5 s once. The guard keeps the Windows
/// taskbar meanwhile: it hides it only when a bar is visible (docs/shell-design.md 3.7).
pub const WARM_SLOW_MS: u32 = 4000;

/// A warm-up that runs this long is stuck, not slow: the UI leaves with an error exit and the guard starts a new one or
/// gives up and restores the taskbar.
pub const WARM_FATAL_MS: u32 = 60_000;
const _: () = assert!(WARM_SLOW_MS < WARM_FATAL_MS);

/// What the warm-up's deadline timer does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarmStep {
    /// The warm-up ended: nothing to do.
    Over,
    /// Still running at [`WARM_SLOW_MS`]: log it, check again in `rearm_ms`.
    Slow { rearm_ms: u32 },
    /// Still running at [`WARM_FATAL_MS`]: leave with an error.
    Fatal,
}

/// The deadline timer fired. `slow_seen`: the first deadline passed already.
pub fn warm_step(running: bool, slow_seen: bool) -> WarmStep {
    match (running, slow_seen) {
        (false, _) => WarmStep::Over,
        (true, false) => WarmStep::Slow {
            rearm_ms: WARM_FATAL_MS - WARM_SLOW_MS,
        },
        (true, true) => WarmStep::Fatal,
    }
}

/// The machine slept or woke while the warm-up ran: the time it slept is not the warm-up's, so the deadlines start over
/// (`Some(first deadline)` while it runs). Without it a sleep during a slow start ends the UI at the resume.
pub fn warm_restart(running: bool) -> Option<u32> {
    running.then_some(WARM_SLOW_MS)
}

/// The worker's result goes into the slot; `false` when the slot was abandoned (the caller drops `made`).
pub(super) fn store<T>(slot: &Mutex<Warm<T>>, made: Result<T, String>) -> bool {
    let Ok(mut w) = slot.lock() else { return false };
    if matches!(*w, Warm::Abandoned) {
        return false;
    }
    *w = Warm::Ready(made);
    true
}

/// Windows wait while the worker runs.
pub(super) fn is_running<T>(slot: &Mutex<Warm<T>>) -> bool {
    slot.lock().is_ok_and(|w| matches!(*w, Warm::Running))
}

/// Stops the wait: `true` when the worker was still running. A result already stored stays for `take`.
pub(super) fn abandon<T>(slot: &Mutex<Warm<T>>) -> bool {
    let Ok(mut w) = slot.lock() else { return false };
    if matches!(*w, Warm::Running) {
        *w = Warm::Abandoned;
        return true;
    }
    false
}

/// The finished device, once. A failed warm-up gives nothing and stays in the slot for [`failure`]; a running, idle,
/// abandoned or failed slot is left as it is.
pub(super) fn take<T>(slot: &Mutex<Warm<T>>) -> Option<T> {
    let mut w = slot.lock().ok()?;
    match std::mem::replace(&mut *w, Warm::Idle) {
        Warm::Ready(Ok(made)) => Some(made),
        other => {
            *w = other;
            None
        }
    }
}

/// What a failed warm-up asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarmFailure {
    /// No failure to handle.
    None,
    /// The slot is `Running` again: the caller starts the worker once more.
    Retried,
    /// Retries used up: the slot stays `Failed`.
    Failed,
}

/// Handles a failed result (`Ready(Err)`, a worker that errored, panicked or never started): a retry while `retries`
/// lasts, else `Failed`. A UI thread never builds the device itself: that is the very call that can block for 20 s.
pub(super) fn failure<T>(slot: &Mutex<Warm<T>>, retries: &AtomicU8) -> WarmFailure {
    let Ok(mut w) = slot.lock() else {
        return WarmFailure::None;
    };
    match &*w {
        Warm::Ready(Err(e)) => {
            let left = retries.load(Ordering::SeqCst);
            if left > 0 {
                retries.store(left - 1, Ordering::SeqCst);
                log::warn!("GPU warm-up failed: {e}; starting it again");
                *w = Warm::Running;
                WarmFailure::Retried
            } else {
                log::error!("GPU warm-up failed again: {e}; the UI leaves");
                *w = Warm::Failed;
                WarmFailure::Failed
            }
        }
        Warm::Failed => WarmFailure::Failed,
        _ => WarmFailure::None,
    }
}

/// Held by the worker: writes the result, or `Err("panicked")` when the worker unwinds before it did, and tells the UI
/// thread either way.
pub(super) struct Finisher<'a, T> {
    slot: &'a Mutex<Warm<T>>,
    notify: fn(),
    done: bool,
}

impl<'a, T> Finisher<'a, T> {
    pub(super) fn new(slot: &'a Mutex<Warm<T>>, notify: fn()) -> Self {
        Self {
            slot,
            notify,
            done: false,
        }
    }

    /// The slot is not wanted any more (abandoned): nothing is stored, nobody is told.
    pub(super) fn cancel(mut self) {
        self.done = true;
    }

    pub(super) fn finish(mut self, made: Result<T, String>) {
        self.done = true;
        if !store(self.slot, made) {
            log::warn!("GPU warm-up finished after the UI stopped waiting: its device is dropped");
        }
        (self.notify)();
    }
}

impl<T> Drop for Finisher<'_, T> {
    fn drop(&mut self) {
        if !self.done {
            store(self.slot, Err("panicked".into()));
            (self.notify)();
        }
    }
}

/// Starts making the instance, adapter, device and pipelines on a worker thread (about 0.3 s, most of it in the driver).
/// The windows are created and laid out meanwhile; their first draw takes the result (`acquire`), and a window that
/// asks before it is ready waits ([`warming`]) and is redrawn by the `WM_APP_SYSTEM` the worker posts when it is done.
/// A warm-up never makes the UI thread call the driver: it is waited for off-thread ([`warm_step`]) and abandoned
/// ([`abandon_warm_up`]) only when the UI leaves because it is stuck. One that fails (an error, a panic, no thread) is
/// started once more ([`failure`]); the second failure ends the UI too ([`warm_failed`]).
pub fn warm_up() {
    // A source thread that ends wakes a replacement that waits for it (`replace::holder_gone`).
    dbb_win::backdrop::holders::set_worker_end_hook(replace::holder_gone);
    if let Ok(mut w) = WARM.lock() {
        *w = Warm::Running;
    }
    start_worker();
}

/// What [`begin_rebuild`] decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rebuild {
    /// No lost device, or a warm-up has the slot already (running, or its result waits to be taken).
    NotNeeded,
    /// The slot is `Running` now: the caller starts the worker.
    Started,
    /// The old device is still held by this many renders, handle copies and source threads: nothing is started, a new
    /// device would fail.
    Held(usize),
}

/// A lost device is to be replaced: when `loss` is `Some`, the slot is `Idle` and no render holds the old device any
/// more, the slot goes to `Running` and the retries are set. The worker waits before each attempt only when the driver
/// removed the device (it may still be resetting); a display that moved to another adapter has nothing to wait for.
pub(super) fn begin_rebuild<T>(
    loss: Option<Loss>,
    slot: &Mutex<Warm<T>>,
    retries: &AtomicU8,
    replacing: &AtomicBool,
    rebuilding: &AtomicBool,
) -> Rebuild {
    let Some(loss) = loss else {
        return Rebuild::NotNeeded;
    };
    let Ok(mut w) = slot.lock() else {
        return Rebuild::NotNeeded;
    };
    if !matches!(*w, Warm::Idle) {
        return Rebuild::NotNeeded;
    }
    if loss.holders > 0 {
        return Rebuild::Held(loss.holders);
    }
    *w = Warm::Running;
    let removed = loss.expect.removed;
    let tries = if removed {
        REBUILD_RETRIES
    } else {
        WARM_RETRIES
    };
    retries.store(tries, Ordering::SeqCst);
    replacing.store(true, Ordering::SeqCst);
    rebuilding.store(removed, Ordering::SeqCst);
    Rebuild::Started
}

/// The shared device was flagged lost (a driver reset, a failed present, another adapter for the display): once nothing
/// holds it any more (the windows' renders, the handle copies and threads of their sources), a new one is made on the
/// worker thread, and the windows, which show the DWM glass alone, wait for the message that ends it. Once per loss;
/// `true` when it started the worker. While something still holds the old device nothing starts (`warn` logs that, once
/// per loss): whoever lets go last posts `WM_APP_SYSTEM`, and the app's retry timer looks again meanwhile.
pub fn rebuild_lost_device(warn: bool) -> bool {
    // Armed before the holders are counted: one that lets go in between posts the wake-up.
    replace::watch_holders();
    let loss = pending_loss();
    match begin_rebuild(loss, &WARM, &WARM_RETRIES_LEFT, &REPLACING, &REBUILDING) {
        Rebuild::NotNeeded => {
            replace::stop_watching();
            false
        }
        Rebuild::Held(n) => {
            if warn && replace::first_wait_log() {
                log::warn!("GPU device lost: {n} holder(s) (renders, device handles, source threads) still hold the old device; the new one waits for them");
            }
            false
        }
        Rebuild::Started => {
            replace::stop_watching();
            if let Some(loss) = loss {
                replace::begin(loss.expect);
                if loss.expect.removed {
                    log::info!("GPU device lost: a new one is made on the worker thread; the bars show the DWM glass meanwhile");
                } else {
                    // Not removed by the driver: a display that moved to another adapter, or a present that failed on a
                    // device that still answers.
                    log::info!("GPU device replaced (not removed by the driver): a new one is made on the worker thread");
                }
            }
            start_worker();
            true
        }
    }
}

/// A lost device is being replaced (or waits for its replacement to start): a failed warm-up then is a driver's trouble,
/// not the shell's (`App::on_system` restarts instead of failing). Set when the replacement starts and cleared when the
/// new device is installed; while the old device is still held (nothing started) it is still `false`.
pub fn replacing() -> bool {
    REPLACING.load(Ordering::SeqCst)
}

/// The worker thread of a warm-up whose slot is `Running`. A thread that cannot start is a failed warm-up.
fn start_worker() {
    let started = std::thread::Builder::new()
        .name("gpu-warm".into())
        .spawn(|| {
            let finisher = Finisher::new(&WARM, crate::msgs::post_system);
            if REBUILDING.load(Ordering::SeqCst) {
                std::thread::sleep(REBUILD_WAIT);
                // The UI may have left meanwhile: nothing is built during the shutdown.
                if !is_running(&WARM) {
                    finisher.cancel();
                    return;
                }
            }
            // While a lost device is replaced, a device on the software adapter (or on another adapter than the old
            // one's) is D3D12's fallback for a removed device that is still referenced, never the recovery: it is
            // refused here, so the retries and then the restart of the app get the hardware device.
            let made =
                crate::trace::timed("GPU warm-up (instance, adapter, device, pipelines)", || {
                    LayerDevice::headless("dbb-shell")
                        .and_then(replace::vet_device)
                        .map(|d| Box::new(build_shared(d)))
                });
            finisher.finish(made);
        });
    if let Err(e) = started {
        store(&WARM, Err(format!("thread: {e}")));
        crate::msgs::post_system();
    }
}

/// The warm-up is still running, or a lost device waits for its replacement to start: a window that wants its GPU side
/// waits for the message that ends it.
pub fn warming() -> bool {
    warm_running() || (loss_pending() && is_idle(&WARM))
}

/// The worker of a warm-up runs now (a lost device that waits for its worker does not count).
pub fn warm_running() -> bool {
    is_running(&WARM)
}

/// No warm-up has the slot.
pub(super) fn is_idle<T>(slot: &Mutex<Warm<T>>) -> bool {
    slot.lock().is_ok_and(|w| matches!(*w, Warm::Idle))
}

/// A failed warm-up not handled yet, or one handled without a retry left.
pub(super) fn has_failed<T>(slot: &Mutex<Warm<T>>) -> bool {
    slot.lock()
        .is_ok_and(|w| matches!(*w, Warm::Ready(Err(_)) | Warm::Failed))
}

/// `App::on_system`: a failed warm-up is started again once on the worker ([`WarmFailure::Retried`]); the second failure
/// is [`WarmFailure::Failed`], and the app leaves.
pub fn settle_warm_failure() -> WarmFailure {
    let outcome = failure(&WARM, &WARM_RETRIES_LEFT);
    if outcome == WarmFailure::Retried {
        start_worker();
    }
    outcome
}

/// The warm-up is stuck and the UI is leaving: a worker that finishes later drops what it made. `true` when it was still
/// running.
pub fn abandon_warm_up() -> bool {
    abandon(&WARM)
}

/// The first steps of [`acquire`], with no window: the shared device when there is one (`Some`), `Ok(None)` when the
/// warm device waits in the slot to be installed, and `Err` while the windows must wait: the worker runs, or a lost device
/// waits for its holders (nothing starts then), or the warm-up failed.
pub(super) fn current_or_wait() -> Result<Option<Rc<Shared>>, String> {
    retire_lost();
    let current = CURRENT.with(|c| c.borrow().clone());
    if current.is_some() {
        return Ok(current);
    }
    if warming() {
        return Err("the GPU is still warming up".into());
    }
    // A failed warm-up is never replaced by a device made on this thread (that call can block for 20 s): the app starts
    // it again, or leaves (`settle_warm_failure`, from the `WM_APP_SYSTEM` the worker posts).
    if has_failed(&WARM) {
        return Err("the GPU warm-up failed".into());
    }
    Ok(None)
}

/// A swap chain for `overlay` on the shared device, making the device first when there is none (or only a lost one).
pub(super) fn acquire(
    overlay: &OverlayTarget,
    size: [u32; 2],
) -> Result<(Rc<Shared>, WindowSurface), String> {
    if let Some(shared) = current_or_wait()? {
        let (surface, _) =
            shared
                .device
                .visual_surface(overlay, size, PresentRequest::AutoVsync)?;
        return Ok((shared, surface));
    }
    // The warm device was made without a surface: this is the first time it meets one. A surface it cannot make
    // (format, alpha mode, adapter that cannot present) sends the window to the old path with a device of its own.
    let warm = take(&WARM).and_then(|shared| {
        let shared = Rc::new(*shared);
        match shared
            .device
            .visual_surface(overlay, size, PresentRequest::AutoVsync)
        {
            Ok((surface, choice)) => {
                log::info!("glass GPU: present mode {:?}", choice.used);
                crate::memtrace::note_device(&shared.device.gpu.device);
                Some((shared, surface))
            }
            Err(e) => {
                log::warn!(
                    "GPU warm device cannot present to the first window: {e}; making a new device"
                );
                None
            }
        }
    });
    let made = match warm {
        Some(made) => Ok(made),
        // Also judged while a lost device is replaced: the software adapter is no recovery.
        None => new_shared(overlay, size).and_then(|(shared, surface)| {
            replace::vet_installed(shared.luid, shared.software, &shared.device.gpu.info.name)?;
            Ok((shared, surface))
        }),
    };
    let (shared, surface) = match made {
        Ok(made) => made,
        Err(e) => {
            // The device taken from the slot is gone and no worker runs: the failure goes into the slot, or the windows
            // would wait for the replacement for ever (`warming`: a loss pending and an idle slot).
            if loss_pending() {
                replace::fail_install(&WARM, &e);
            }
            return Err(e);
        }
    };
    REPLACING.store(false, Ordering::SeqCst);
    REBUILDING.store(false, Ordering::SeqCst);
    track(&shared);
    CURRENT.with(|c| *c.borrow_mut() = Some(shared.clone()));
    recovered();
    Ok((shared, surface))
}
