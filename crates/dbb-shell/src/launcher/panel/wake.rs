//! The popup's one timer, shared by what the panel waits for: the session's deadline (files debounce, files answer,
//! arming) and the caret's blink. Pure: the panel tells it the clock and asks which request to make.

use dbb_launcher::session::Timer;

use crate::popup::TimerRequest;

/// Without input for this long the caret stops blinking and stays on (an idle panel costs nothing).
pub(super) const BLINK_IDLE_MS: u64 = 10_000;

#[derive(Debug, Default)]
pub(super) struct Wake {
    /// The session's next deadline, in the panel's milliseconds.
    session: Option<u64>,
    blink: Option<u64>,
    /// What the OS timer does must be said again.
    dirty: bool,
}

/// Which deadlines had passed when the timer fired.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Fired {
    pub session: bool,
    pub blink: bool,
}

impl Wake {
    /// The session's answer to a call that took a clock: `Keep` leaves its deadline, `Start` replaces it, `Stop` drops it.
    pub(super) fn session(&mut self, timer: Timer, now: u64) {
        match timer {
            Timer::Keep => {}
            Timer::Start(ms) => {
                self.session = Some(now + u64::from(ms));
                self.dirty = true;
            }
            Timer::Stop => {
                if self.session.take().is_some() {
                    self.dirty = true;
                }
            }
        }
    }

    /// The caret blinks again at `due` (`None`: it does not).
    pub(super) fn blink(&mut self, due: Option<u64>) {
        if self.blink != due {
            self.blink = due;
            self.dirty = true;
        }
    }

    pub(super) fn blinking(&self) -> bool {
        self.blink.is_some()
    }

    /// The OS timer fired (the host killed it): which deadlines are due now. They are cleared; the panel sets them again
    /// from what it does about them. Whatever is left needs the timer again.
    pub(super) fn fired(&mut self, now: u64) -> Fired {
        let due = |d: &mut Option<u64>| d.is_some_and(|t| t <= now) && d.take().is_some();
        let fired = Fired {
            session: due(&mut self.session),
            blink: due(&mut self.blink),
        };
        self.dirty = true;
        fired
    }

    /// What to ask the host for after this event; nothing when nothing changed.
    pub(super) fn request(&mut self, now: u64) -> TimerRequest {
        if !std::mem::take(&mut self.dirty) {
            return TimerRequest::Keep;
        }
        match [self.session, self.blink].into_iter().flatten().min() {
            Some(due) => {
                TimerRequest::Arm(due.saturating_sub(now).clamp(1, u64::from(u32::MAX)) as u32)
            }
            None => TimerRequest::Cancel,
        }
    }
}

#[cfg(test)]
mod tests;
