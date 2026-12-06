//! The one deadline of the refraction windows: a high-resolution waitable timer in the message loop's wait set.
//!
//! The 60 fps cap, the first-frame wait of a start, the steps of a scheme cross-fade and the luma gate all need a wake-up
//! at an instant (`GlassWindow::backdrop_deadline`). A `SetTimer` timer fires on the 15.6 ms system tick, which would turn
//! a 16.7 ms cap into 31 ms frames; a high-resolution waitable timer fires within a fraction of a millisecond, costs
//! nothing while it is not armed, and wakes nothing else. It is armed only while a window has a deadline and cancelled when
//! none has, so a desktop that stays still keeps the thread asleep.

use std::time::Instant;

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::Threading::{CancelWaitableTimer, CreateWaitableTimerExW, SetWaitableTimer},
    },
};

/// `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`.
const HIGH_RESOLUTION: u32 = 0x2;
/// `TIMER_ALL_ACCESS`.
const ALL_ACCESS: u32 = 0x1F_0003;

/// 100 ns ticks until `at`, negative (relative) as `SetWaitableTimer` wants; at least one tick. `None` when `at` is not
/// after `now`: due at once.
pub fn relative_due(now: Instant, at: Instant) -> i64 {
    let ticks = at.saturating_duration_since(now).as_nanos() / 100;
    -(ticks.clamp(1, i64::MAX as u128) as i64)
}

/// A one-shot timer that wakes the message loop's wait.
pub struct OneShot {
    handle: HANDLE,
    armed: Option<Instant>,
}

impl OneShot {
    /// A high-resolution timer, or a normal one where the flag is not supported.
    pub fn new() -> Result<Self, String> {
        // SAFETY: plain calls with no name and default security; the handle is closed in `Drop`.
        let handle = unsafe {
            CreateWaitableTimerExW(None, PCWSTR::null(), HIGH_RESOLUTION, ALL_ACCESS)
                .or_else(|_| CreateWaitableTimerExW(None, PCWSTR::null(), 0, ALL_ACCESS))
        }
        .map_err(|e| format!("CreateWaitableTimerExW: {e}"))?;
        Ok(Self {
            handle,
            armed: None,
        })
    }

    /// The handle for the wait set.
    pub fn handle(&self) -> HANDLE {
        self.handle
    }

    /// The instant the timer is set for, if it is armed.
    #[cfg(test)]
    pub fn armed(&self) -> Option<Instant> {
        self.armed
    }

    /// Sets the timer for `deadline` (replacing an earlier setting); `None` cancels it. Only a change costs a call.
    pub fn set(&mut self, deadline: Option<Instant>) {
        if self.armed == deadline {
            return;
        }
        match deadline {
            Some(at) => {
                let due = relative_due(Instant::now(), at);
                // SAFETY: `due` outlives the call; no completion routine; the handle is ours.
                if let Err(e) = unsafe { SetWaitableTimer(self.handle, &due, 0, None, None, false) }
                {
                    log::warn!("SetWaitableTimer: {e}");
                    return;
                }
            }
            None => {
                // SAFETY: the handle is ours; cancelling a timer that is not set is fine.
                let _ = unsafe { CancelWaitableTimer(self.handle) };
            }
        }
        self.armed = deadline;
    }

    /// The wait returned for this handle: the timer fired and is not armed any more.
    pub fn fired(&mut self) {
        self.armed = None;
    }
}

impl Drop for OneShot {
    fn drop(&mut self) {
        // SAFETY: the handle was made in `new` and is closed once.
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_due_time_is_relative_in_100_ns_ticks() {
        let t0 = Instant::now();
        assert_eq!(relative_due(t0, t0 + Duration::from_millis(16)), -160_000);
        assert_eq!(relative_due(t0, t0 + Duration::from_secs(2)), -20_000_000);
    }

    #[test]
    fn a_deadline_in_the_past_is_due_at_once() {
        let t0 = Instant::now();
        assert_eq!(relative_due(t0 + Duration::from_secs(1), t0), -1);
        assert_eq!(relative_due(t0, t0), -1);
    }

    #[test]
    fn the_timer_is_armed_only_while_a_deadline_is_set() {
        let Ok(mut t) = OneShot::new() else { return };
        assert_eq!(
            t.armed(),
            None,
            "a new timer is not armed: it wakes nothing"
        );
        let d = Instant::now() + Duration::from_secs(60);
        t.set(Some(d));
        assert_eq!(t.armed(), Some(d));
        t.set(Some(d));
        assert_eq!(t.armed(), Some(d), "the same deadline again is no call");
        t.set(None);
        assert_eq!(t.armed(), None);
    }

    #[test]
    fn a_timer_that_fires_wakes_a_wait_once() {
        use windows::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};
        let Ok(mut t) = OneShot::new() else { return };
        t.set(Some(Instant::now() + Duration::from_millis(5)));
        // SAFETY: the handle is ours and alive.
        let r = unsafe { WaitForSingleObject(t.handle(), 2000) };
        assert_eq!(r, WAIT_OBJECT_0, "fired");
        t.fired();
        // One-shot: it does not fire again.
        // SAFETY: as above.
        let again = unsafe { WaitForSingleObject(t.handle(), 30) };
        assert_ne!(again, WAIT_OBJECT_0);
    }
}
