//! [`OneShot`]: a thread-pool timer that fires once when armed and costs nothing while it is not (no thread, no wake-up).
//!
//! Used by the feed to publish a frame that was dropped unchecked after a "same pixels" check and has no successor
//! ([`Recheck`](super::gate::Recheck)).

use std::ffi::c_void;

use windows::Win32::{
    Foundation::FILETIME,
    System::Threading::{
        CloseThreadpoolTimer, CreateThreadpoolTimer, SetThreadpoolTimer, WaitForThreadpoolTimerCallbacks,
        PTP_CALLBACK_INSTANCE, PTP_TIMER,
    },
};

use super::error::{win32, Result};

type Callback = Box<dyn Fn() + Send + Sync>;

/// The timer and the closure it calls. Dropping it cancels the timer and waits for a callback that is running.
pub struct OneShot {
    timer: PTP_TIMER,
    /// Owned by the timer (the callback's context pointer); freed after the timer is closed.
    callback: *mut Callback,
}

// SAFETY: a thread-pool timer can be set and closed from any thread; the closure is `Send + Sync`.
unsafe impl Send for OneShot {}
// SAFETY: as above.
unsafe impl Sync for OneShot {}

/// Arms or disarms the timer of a [`OneShot`] from any thread. Valid as long as the `OneShot` lives: keep it in
/// something that the `OneShot` outlives, or only use it under a lock that the owner of the timer takes before it
/// drops it.
#[derive(Clone, Copy)]
pub struct TimerHandle(isize);

unsafe extern "system" fn run(_instance: PTP_CALLBACK_INSTANCE, context: *mut c_void, _timer: PTP_TIMER) {
    // SAFETY: `context` is the `Callback` box of the `OneShot`, alive until the timer is closed (after the callbacks
    // were waited for).
    let callback = unsafe { &*(context as *const Callback) };
    // A panic must not unwind into the thread pool.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(callback));
}

impl OneShot {
    /// A disarmed timer that calls `f` on a pool thread each time it fires.
    pub fn new(f: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let callback: *mut Callback = Box::into_raw(Box::new(Box::new(f) as Callback));
        // SAFETY: `run` matches the callback type; the context stays valid until `Drop`.
        match unsafe { CreateThreadpoolTimer(Some(run), Some(callback.cast()), None) } {
            Ok(timer) => Ok(Self { timer, callback }),
            Err(e) => {
                // SAFETY: made above and not shared.
                drop(unsafe { Box::from_raw(callback) });
                Err(win32("CreateThreadpoolTimer")(e))
            }
        }
    }

    /// The handle to arm and disarm it.
    pub fn handle(&self) -> TimerHandle {
        TimerHandle(self.timer.0)
    }
}

/// `delay_100ns` from now as a relative due time (a negative `FILETIME`), at least 1 (zero would mean "never").
fn relative_due(delay_100ns: i64) -> FILETIME {
    let due = -delay_100ns.max(1);
    FILETIME { dwLowDateTime: due as u64 as u32, dwHighDateTime: ((due as u64) >> 32) as u32 }
}

impl TimerHandle {
    /// Fires once after `delay_100ns` (at least 1); replaces a due time that was set before.
    pub fn arm(self, delay_100ns: i64) {
        let due = relative_due(delay_100ns);
        // SAFETY: the timer is live (see the type's contract); `due` lives for the call; no period, no window.
        unsafe { SetThreadpoolTimer(PTP_TIMER(self.0), Some(&due), 0, Some(0)) };
    }

    /// Cancels a due time that has not fired yet. A callback that already started still runs: it must find nothing to do.
    /// Never waits.
    pub fn disarm(self) {
        // SAFETY: as above; a null due time cancels.
        unsafe { SetThreadpoolTimer(PTP_TIMER(self.0), None, 0, None) };
    }
}

impl Drop for OneShot {
    fn drop(&mut self) {
        // SAFETY: the timer is ours; once no due time is set and the callbacks are waited for, nothing uses the context.
        unsafe {
            SetThreadpoolTimer(self.timer, None, 0, None);
            WaitForThreadpoolTimerCallbacks(self.timer, true);
            CloseThreadpoolTimer(self.timer);
            drop(Box::from_raw(self.callback));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicU32, Ordering},
        mpsc, Arc,
    };
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_due_time_is_negative_relative_and_never_zero() {
        let f = relative_due(1_000_000);
        assert_eq!(((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)) as i64, -1_000_000);
        let f = relative_due(0);
        assert_eq!(((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)) as i64, -1);
        let f = relative_due(-50);
        assert_eq!(((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)) as i64, -1);
    }

    #[test]
    fn an_armed_timer_fires_once_and_a_disarmed_one_never() {
        let (tx, rx) = mpsc::channel();
        let count = Arc::new(AtomicU32::new(0));
        let c = count.clone();
        let timer = OneShot::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(());
        })
        .expect("timer");
        let handle = timer.handle();
        assert!(rx.recv_timeout(Duration::from_millis(60)).is_err(), "not armed: nothing fires");
        handle.arm(100_000);
        rx.recv_timeout(Duration::from_secs(2)).expect("fires");
        assert!(rx.recv_timeout(Duration::from_millis(60)).is_err(), "one shot");
        handle.arm(10_000_000);
        handle.disarm();
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err(), "disarmed");
        drop(timer);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}
