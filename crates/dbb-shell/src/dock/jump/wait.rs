//! The budget of a menu that waits for its jump list (`docs/dock-extras.md` 3.8). Pure: every call takes the time in
//! milliseconds, so the tests run on a fake clock; [`now_ms`] is the real one.
//!
//! The icon menu asks the worker at the right click and, when the answer is not there yet, waits for it until 150 ms
//! after the click: it opens on the answer of its own ticket or at the timer, whichever comes first. An answer for an
//! older ticket (an earlier click that timed out, or one replaced by a newer click) is ignored here and only fills the
//! worker's cache.

use std::{sync::OnceLock, time::Instant};

/// How long after the right click the menu waits for the jump list.
pub const BUDGET_MS: u64 = 150;

/// Milliseconds on a monotonic clock, from the first call.
#[allow(dead_code)] // first caller: JL3
pub fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// What [`Waiter::begin`] decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // first caller: JL3
pub enum Begin {
    /// Wait: arm `TIMER_JUMP_BUDGET` for this many milliseconds.
    Armed(u32),
    /// The budget is already spent: open without the jump list.
    Expired,
}

/// What [`Waiter::timer`] decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // first caller: JL3
pub enum Timer {
    /// Nothing is waiting (a timer that fired after the answer): ignore it.
    Idle,
    /// The timer fired early: arm it again for this many milliseconds.
    Rearm(u32),
    /// The budget is spent: open the menu without the jump list.
    Open,
}

#[derive(Clone, Copy, Debug)]
struct Wait {
    ticket: u64,
    deadline_ms: u64,
}

/// Hands out tickets and holds the one menu that waits (a new right click replaces it).
#[derive(Debug, Default)]
#[allow(dead_code)] // first caller: JL3
pub struct Waiter {
    last_ticket: u64,
    current: Option<Wait>,
}

#[allow(dead_code)] // first caller: JL3
impl Waiter {
    /// A new ticket, never 0 and never used before.
    pub fn issue(&mut self) -> u64 {
        self.last_ticket += 1;
        self.last_ticket
    }

    /// The menu for `ticket`, asked for at `requested_ms`, finds no answer ready at `now_ms`. Replaces any earlier wait.
    pub fn begin(&mut self, ticket: u64, requested_ms: u64, now_ms: u64) -> Begin {
        let deadline_ms = requested_ms.saturating_add(BUDGET_MS);
        let left = deadline_ms.saturating_sub(now_ms);
        if left == 0 {
            self.current = None;
            return Begin::Expired;
        }
        self.current = Some(Wait {
            ticket,
            deadline_ms,
        });
        Begin::Armed(left as u32)
    }

    /// `WM_APP_JUMP` for `ticket`: true when the menu waits for exactly this one (it stops waiting and opens with the
    /// answer); false for a stale ticket.
    pub fn answer(&mut self, ticket: u64) -> bool {
        if self.current.is_some_and(|w| w.ticket == ticket) {
            self.current = None;
            return true;
        }
        false
    }

    /// `TIMER_JUMP_BUDGET` at `now_ms`.
    pub fn timer(&mut self, now_ms: u64) -> Timer {
        let Some(wait) = self.current else {
            return Timer::Idle;
        };
        match wait.deadline_ms.saturating_sub(now_ms) {
            0 => {
                self.current = None;
                Timer::Open
            }
            left => Timer::Rearm(left as u32),
        }
    }

    /// The menu is gone (closed, or replaced by another kind): stop waiting.
    pub fn cancel(&mut self) {
        self.current = None;
    }

    /// A menu waits.
    pub fn is_waiting(&self) -> bool {
        self.current.is_some()
    }
}

#[cfg(test)]
mod tests;
