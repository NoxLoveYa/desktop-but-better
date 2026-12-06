//! [`PoolWait`]: a thread-pool wait on an event that costs nothing while it is not armed (no thread, no wake-up).
//!
//! Used by the feed to run the frame that found no free slot in the ring when fence B reaches the slot's read
//! (`D3D12 SetEventOnCompletion` signals the event), and by the device pool to hear of a removed capture device
//! (`RegisterDeviceRemovedEvent` signals it). Same shape as [`OneShot`](crate::backdrop::timer::OneShot).

use std::{
    ffi::c_void,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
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

/// The value a fence has completed so far.
type Completed = Box<dyn Fn() -> u64 + Send + Sync>;

/// The wait, its auto-reset event and the closure it calls. Dropping it cancels the wait and waits for a callback that
/// is running; an event that a fence may still signal ([`PoolWait::fenced`]) is closed later, on the pool, once the fence
/// has got past every value registered on it.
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
    /// The highest fence value registered on `event` ([`WaitHandle::arm_for`]).
    highest: AtomicU64,
    /// The fence's completed value, for a wait whose event a fence signals; `None` when nothing but the owner does.
    completed: Option<Completed>,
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
        Self::make(Box::new(f), None)
    }

    /// As [`new`](Self::new), for an event that a fence signals (registered with [`WaitHandle::arm_for`]).
    /// `completed` reads the fence's completed value. A fence signals an event when it reaches the value it was
    /// registered for, whatever happened to the wait, so dropping the wait does not close the event while a value that
    /// was registered on it is still ahead of the fence: the closer on the pool does, once the fence is there.
    pub fn fenced(
        f: impl Fn() + Send + Sync + 'static,
        completed: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Result<Self> {
        Self::make(Box::new(f), Some(Box::new(completed)))
    }

    fn make(callback: Callback, completed: Option<Completed>) -> Result<Self> {
        let event = Event::new(false).map_err(win32("CreateEventW"))?;
        let inner: *mut Inner = Box::into_raw(Box::new(Inner {
            callback,
            event,
            closing: AtomicBool::new(false),
            highest: AtomicU64::new(0),
            completed,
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

    /// [`arm`](Self::arm), then `register` (which makes a fence signal the event once it reaches `value`, e.g. a
    /// `SetEventOnCompletion`) with `value` noted as the highest registered on the event: the owner does not close the
    /// event before the fence is past it. `false` (disarmed, nothing noted) when the owner is dropping the wait or
    /// `register` refused. Calls must not run at the same time (the feed makes them under its handler's lock).
    pub fn arm_for(self, value: u64, register: impl FnOnce(HANDLE) -> bool) -> bool {
        let Some(event) = self.arm() else {
            return false;
        };
        // SAFETY: as in `arm`.
        let inner = unsafe { &*(self.inner as *const Inner) };
        // Noted before the fence is asked: one that is reached at once signals the event at once.
        let before = inner.highest.fetch_max(value, Ordering::AcqRel);
        if register(event) {
            return true;
        }
        inner.highest.store(before, Ordering::Release);
        self.disarm();
        false
    }

    /// Cancels an arm whose callback has not started. A callback that already started still runs: it must find nothing
    /// to do. Never waits.
    pub fn disarm(self) {
        // SAFETY: as above; a null handle cancels.
        unsafe { SetThreadpoolWait(PTP_WAIT(self.wait), None, None) };
    }
}

/// What a [`release_after`] wait holds: the event it waits on, what must outlive the signal, and how to tell that the fence
/// is past every value registered on the event.
struct Release<T> {
    event: Event,
    held: T,
    /// The highest value registered on `event`.
    highest: u64,
    completed: Box<dyn Fn(&T) -> u64 + Send>,
}

unsafe extern "system" fn release<T>(
    _instance: PTP_CALLBACK_INSTANCE,
    context: *mut c_void,
    wait: PTP_WAIT,
    _result: u32,
) {
    // SAFETY: `context` is the `Release` box made by `release_after`, handed to this one callback only (and to this
    // one wait, which is armed again from here and closed from here: allowed for the callback of the wait itself).
    unsafe {
        let this = &*context.cast::<Release<T>>();
        if (this.completed)(&this.held) < this.highest {
            // Woken by a lower value: a registration of the highest one is still pending and will signal the event.
            SetThreadpoolWait(wait, Some(this.event.0), None);
            return;
        }
        drop(Box::from_raw(context.cast::<Release<T>>()));
        CloseThreadpoolWait(wait);
    }
}

/// Closes `event` and drops `held` once the fence is past `highest`, the highest value that was registered on `event`
/// (`completed` reads the fence's completed value from `held`): at once when it is past already, else on a pool thread
/// that waits for the event and, woken by a lower value, waits again. The caller never waits. Nothing is registered
/// here: the registrations of the values up to `highest` are the ones already pending, each of which signals the event
/// once and must find it open. Returns `false` when the pool could not take it: the event is then leaked, not closed (a
/// fence may still signal the handle, and a closed handle may be another object's by then), `held` is dropped.
pub fn release_after<T: Send + 'static>(
    event: Event,
    held: T,
    highest: u64,
    completed: impl Fn(&T) -> u64 + Send + 'static,
) -> bool {
    if completed(&held) >= highest {
        return true;
    }
    let handle = event.0;
    let context = Box::into_raw(Box::new(Release {
        event,
        held,
        highest,
        completed: Box::new(completed),
    }));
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
    true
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
            let Inner {
                callback,
                event,
                highest,
                completed,
                ..
            } = *Box::from_raw(self.inner);
            drop(callback);
            // A fence may still signal the event (a cancelled wait does not cancel what was registered on the event):
            // the owner never waits for it, the closer on the pool closes the event once the fence is past it.
            if let Some(completed) = completed {
                release_after(event, completed, highest.into_inner(), |f| f());
            }
        }
    }
}
