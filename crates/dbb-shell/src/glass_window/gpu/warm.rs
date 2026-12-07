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

use super::device::{build_shared, new_shared, track, Shared, CURRENT};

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
/// The warm-up in progress replaces a lost device.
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
    if let Ok(mut w) = WARM.lock() {
        *w = Warm::Running;
    }
    start_worker();
}

/// A lost device is to be replaced: the slot goes from `Idle` to `Running` and the retries are set. `false` when the
/// device is not lost or a warm-up has the slot already (running, or its result waits to be taken). The caller starts the
/// worker.
pub(super) fn begin_rebuild<T>(
    lost: bool,
    slot: &Mutex<Warm<T>>,
    retries: &AtomicU8,
    rebuilding: &AtomicBool,
) -> bool {
    if !lost {
        return false;
    }
    let Ok(mut w) = slot.lock() else { return false };
    if !matches!(*w, Warm::Idle) {
        return false;
    }
    *w = Warm::Running;
    retries.store(REBUILD_RETRIES, Ordering::SeqCst);
    rebuilding.store(true, Ordering::SeqCst);
    true
}

/// The shared device was flagged lost (a driver reset, a failed present): a new one is made on the worker thread, and
/// the windows, which dropped their renders and show the DWM glass alone, wait for the message that ends it. Once per
/// loss; `true` when it started the worker.
pub fn rebuild_lost_device() -> bool {
    let lost = CURRENT.with(|c| c.borrow().as_ref().is_some_and(|s| s.is_lost()));
    if !begin_rebuild(lost, &WARM, &WARM_RETRIES_LEFT, &REBUILDING) {
        return false;
    }
    log::info!("GPU device lost: a new one is made on the worker thread; the bars show the DWM glass meanwhile");
    start_worker();
    true
}

/// The worker thread of a warm-up whose slot is `Running`. A thread that cannot start is a failed warm-up.
fn start_worker() {
    let started = std::thread::Builder::new()
        .name("gpu-warm".into())
        .spawn(|| {
            let finisher = Finisher::new(&WARM, crate::msgs::post_system);
            if REBUILDING.load(Ordering::SeqCst) {
                std::thread::sleep(REBUILD_WAIT);
            }
            let made =
                crate::trace::timed("GPU warm-up (instance, adapter, device, pipelines)", || {
                    LayerDevice::headless("dbb-shell").map(|d| Box::new(build_shared(d)))
                });
            finisher.finish(made);
        });
    if let Err(e) = started {
        store(&WARM, Err(format!("thread: {e}")));
        crate::msgs::post_system();
    }
}

/// The warm-up is still running: a window that wants its GPU side waits for the message that ends it.
pub fn warming() -> bool {
    is_running(&WARM)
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

/// A swap chain for `overlay` on the shared device, making the device first when there is none (or only a lost one).
pub(super) fn acquire(
    overlay: &OverlayTarget,
    size: [u32; 2],
) -> Result<(Rc<Shared>, WindowSurface), String> {
    let current = CURRENT
        .with(|c| c.borrow().clone())
        .filter(|s| !s.is_lost());
    if let Some(shared) = current {
        let (surface, _) =
            shared
                .device
                .visual_surface(overlay, size, PresentRequest::AutoVsync)?;
        return Ok((shared, surface));
    }
    if warming() {
        return Err("the GPU is still warming up".into());
    }
    // A failed warm-up is never replaced by a device made on this thread (that call can block for 20 s): the app starts
    // it again, or leaves (`settle_warm_failure`, from the `WM_APP_SYSTEM` the worker posts).
    if has_failed(&WARM) {
        return Err("the GPU warm-up failed".into());
    }
    // A lost device is replaced by the worker (a device made here while the driver resets can block).
    if rebuild_lost_device() {
        return Err("the GPU device is being rebuilt".into());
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
    let (shared, surface) = match warm {
        Some(made) => made,
        None => new_shared(overlay, size)?,
    };
    REBUILDING.store(false, Ordering::SeqCst);
    track(&shared);
    CURRENT.with(|c| *c.borrow_mut() = Some(shared.clone()));
    Ok((shared, surface))
}
