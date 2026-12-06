//! [`PoolWait`]: a thread-pool wait on an event that costs nothing while it is not armed (no thread, no wake-up).
//!
//! Used by the feed to run the frame that found no free slot in the ring when fence B reaches the slot's read
//! (`D3D12 SetEventOnCompletion` signals the event), and by the device pool to hear of a removed capture device
//! (`RegisterDeviceRemovedEvent` signals it). Same shape as [`OneShot`](crate::backdrop::timer::OneShot).

use std::{
    ffi::c_void,
    sync::atomic::{AtomicBool, Ordering},
};

use windows::Win32::{
    Foundation::HANDLE,
    System::Threading::{
        CloseThreadpoolWait, CreateThreadpoolWait, SetThreadpoolWait,
        WaitForThreadpoolWaitCallbacks, PTP_CALLBACK_INSTANCE, PTP_WAIT,
    },
};

use super::Event;
use crate::backdrop::error::{win32, Result};

type Callback = Box<dyn Fn() + Send + Sync>;

/// The wait, its auto-reset event and the closure it calls. Dropping it cancels the wait and waits for a callback that
/// is running.
pub struct PoolWait {
    wait: PTP_WAIT,
    /// Owned by the wait (the callback's context pointer); freed after the wait is closed.
    inner: *mut Inner,
}

/// What the callback's context points to.
struct Inner {
    callback: Callback,
    /// The event the wait is on: whoever signals it runs the callback, once per [`WaitHandle::arm`].
    event: Event,
    /// Set when the owner drops the wait: [`WaitHandle::arm`] does nothing from then on, so a callback that is still
    /// running cannot arm it again.
    closing: AtomicBool,
}

// SAFETY: a thread-pool wait can be set and closed from any thread; the closure is `Send + Sync`.
unsafe impl Send for PoolWait {}
// SAFETY: as above.
unsafe impl Sync for PoolWait {}

/// Arms or disarms the wait of a [`PoolWait`] from any thread. Valid as long as the `PoolWait` lives: keep it in
/// something that the `PoolWait` outlives, or only use it under a lock that the owner takes before it drops it.
#[derive(Clone, Copy)]
pub struct WaitHandle {
    wait: isize,
    /// The address of the `Inner`.
    inner: isize,
}

unsafe extern "system" fn run(
    _instance: PTP_CALLBACK_INSTANCE,
    context: *mut c_void,
    _wait: PTP_WAIT,
    _result: u32,
) {
    // SAFETY: `context` is the `Inner` box of the `PoolWait`, alive until the wait is closed (after the callbacks were
    // waited for).
    let inner = unsafe { &*(context as *const Inner) };
    // A panic must not unwind into the thread pool.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (inner.callback)()));
}

impl PoolWait {
    /// A disarmed wait that calls `f` on a pool thread each time its event is signalled after an [`arm`](WaitHandle::arm).
    pub fn new(f: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let event = Event::new(false).map_err(win32("CreateEventW"))?;
        let inner: *mut Inner = Box::into_raw(Box::new(Inner {
            callback: Box::new(f),
            event,
            closing: AtomicBool::new(false),
        }));
        // SAFETY: `run` matches the callback type; the context stays valid until `Drop`.
        match unsafe { CreateThreadpoolWait(Some(run), Some(inner.cast()), None) } {
            Ok(wait) => Ok(Self { wait, inner }),
            Err(e) => {
                // SAFETY: made above and not shared.
                drop(unsafe { Box::from_raw(inner) });
                Err(win32("CreateThreadpoolWait")(e))
            }
        }
    }

    /// The handle to arm and disarm it.
    pub fn handle(&self) -> WaitHandle {
        WaitHandle {
            wait: self.wait.0,
            inner: self.inner as isize,
        }
    }

    /// The event to hand to whatever signals the wait.
    pub fn event(&self) -> HANDLE {
        // SAFETY: `inner` is live until `Drop`.
        unsafe { (*self.inner).event.0 }
    }
}

impl WaitHandle {
    /// Runs the callback once, on a pool thread, when the event is signalled (at once when it is already). Arm before
    /// the event is handed to what signals it. Returns the event; `None` when the owner is dropping the wait.
    pub fn arm(self) -> Option<HANDLE> {
        // SAFETY: the `Inner` lives as long as the wait (see the type's contract).
        let inner = unsafe { &*(self.inner as *const Inner) };
        if inner.closing.load(Ordering::Acquire) {
            return None;
        }
        // SAFETY: the wait is live; the event lives with it; no timeout.
        unsafe { SetThreadpoolWait(PTP_WAIT(self.wait), Some(inner.event.0), None) };
        Some(inner.event.0)
    }

    /// Cancels an arm whose callback has not started. A callback that already started still runs: it must find nothing
    /// to do. Never waits.
    pub fn disarm(self) {
        // SAFETY: as above; a null handle cancels.
        unsafe { SetThreadpoolWait(PTP_WAIT(self.wait), None, None) };
    }
}

/// What a [`release_when_signalled`] wait holds: the event it waits on and what must outlive the signal.
struct Release<T> {
    event: Event,
    _held: T,
}

unsafe extern "system" fn release<T>(
    _instance: PTP_CALLBACK_INSTANCE,
    context: *mut c_void,
    wait: PTP_WAIT,
    _result: u32,
) {
    // SAFETY: `context` is the `Release` box made by `release_when_signalled`, handed to this one callback only; a
    // wait that fired is not armed again, so closing it from its own callback is allowed.
    unsafe {
        drop(Box::from_raw(context.cast::<Release<T>>()));
        CloseThreadpoolWait(wait);
    }
}

/// Closes `event` and drops `held` on a pool thread once `event` is signalled; the caller never waits. `register` is
/// called with the event after the wait is armed and must make something signal it (a fence's `SetEventOnCompletion`);
/// `false` when it could not. Returns `false` when the pool could not take it: the event is then leaked, not closed (what
/// it was registered on may still signal the handle, and a closed handle may be another object's by then), `held` is
/// dropped.
pub fn release_when_signalled<T: Send + 'static>(
    event: Event,
    held: T,
    register: impl FnOnce(HANDLE) -> bool,
) -> bool {
    let handle = event.0;
    let context = Box::into_raw(Box::new(Release { event, _held: held }));
    // SAFETY: `release::<T>` matches the callback type; the context is freed by it or, on failure, below.
    let wait = match unsafe { CreateThreadpoolWait(Some(release::<T>), Some(context.cast()), None) }
    {
        Ok(wait) => wait,
        Err(_) => {
            // SAFETY: made above and not shared.
            let lost = unsafe { Box::from_raw(context) };
            std::mem::forget(lost.event);
            return false;
        }
    };
    // SAFETY: the wait is live and the event is held by its context until the callback ran.
    unsafe { SetThreadpoolWait(wait, Some(handle), None) };
    if register(handle) {
        return true;
    }
    // SAFETY: cancel the wait and make sure no callback runs, then free what it held; the event is leaked as above.
    unsafe {
        SetThreadpoolWait(wait, None, None);
        WaitForThreadpoolWaitCallbacks(wait, true);
        CloseThreadpoolWait(wait);
        let lost = Box::from_raw(context);
        std::mem::forget(lost.event);
    }
    false
}

impl Drop for PoolWait {
    fn drop(&mut self) {
        // SAFETY: the wait is ours; once it is cancelled and the callbacks are waited for, nothing uses the context.
        // `closing` first (see `OneShot`'s drop for the two rounds).
        unsafe {
            (*self.inner).closing.store(true, Ordering::Release);
            SetThreadpoolWait(self.wait, None, None);
            WaitForThreadpoolWaitCallbacks(self.wait, true);
            SetThreadpoolWait(self.wait, None, None);
            WaitForThreadpoolWaitCallbacks(self.wait, true);
            CloseThreadpoolWait(self.wait);
            drop(Box::from_raw(self.inner));
        }
    }
}
