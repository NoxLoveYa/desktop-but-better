//! The rule of the Recycle Bin's state (`docs/dock-extras.md` 5.3), pure: when to ask `dbb-recycle` for a query and what the
//! settle timer does. Whatever the shell's notification said, the query is the truth, so a notification only arms the
//! timer; the timer asks once. One query runs at a time: a change that arrives meanwhile asks again when it ends.

use dbb_win::recycle_bin::BinState;

/// Quiet time after the last notification before one query (`TIMER_BIN_SETTLE`).
pub const SETTLE_MS: u32 = 300;

/// What the owner does with the settle timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    Keep,
    /// (Re)start the one-shot: [`SETTLE_MS`].
    Arm,
    Cancel,
}

/// What the machine asks for after an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Out {
    pub timer: Timer,
    /// Send a query to the worker now.
    pub query: bool,
}

impl Out {
    const NONE: Self = Self {
        timer: Timer::Keep,
        query: false,
    };
}

/// What an answer of the worker changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answered {
    /// The bin turned full or empty: its icon is another one.
    pub icon_changed: bool,
    /// The count or the size differs from the last answer.
    pub state_changed: bool,
    pub out: Out,
}

/// The rule of the one bin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Machine {
    /// The last answer; `None` before the first one.
    state: Option<BinState>,
    /// A query is on the worker.
    in_flight: bool,
    /// Something changed while a query ran: ask again when it ends.
    stale: bool,
    /// The settle timer runs.
    armed: bool,
}

impl Machine {
    /// Asks for a query unless one is on its way (then it asks again when that one ends).
    fn query_now(&mut self) -> bool {
        if self.in_flight {
            self.stale = true;
            return false;
        }
        self.in_flight = true;
        true
    }

    /// The bin was started (or asked for out of turn: the menu's count, a session unlock, the end of our own delete).
    pub fn ask(&mut self) -> Out {
        Out {
            query: self.query_now(),
            ..Out::NONE
        }
    }

    /// The shell said something changed in the bin: the timer starts again (a delete or an empty makes a burst).
    pub fn notified(&mut self) -> Out {
        self.armed = true;
        Out {
            timer: Timer::Arm,
            query: false,
        }
    }

    /// The settle timer fired.
    pub fn settled(&mut self) -> Out {
        if !std::mem::take(&mut self.armed) {
            return Out::NONE;
        }
        Out {
            timer: Timer::Cancel,
            query: self.query_now(),
        }
    }

    /// The worker's answer. An error keeps the last state; a change that came while it ran asks again.
    pub fn answered(&mut self, result: Result<BinState, ()>) -> Answered {
        self.in_flight = false;
        let before = self.state;
        if let Ok(now) = result {
            self.state = Some(now);
        }
        let again = std::mem::take(&mut self.stale);
        let full = |s: Option<BinState>| s.is_some_and(BinState::is_full);
        Answered {
            icon_changed: full(before) != full(self.state),
            state_changed: before != self.state,
            out: if again { self.ask() } else { Out::NONE },
        }
    }

    /// The bin is drawn full: anything is in a bin. Empty until the first answer.
    pub fn is_full(&self) -> bool {
        self.state.is_some_and(BinState::is_full)
    }

    /// Items in the bins as last read (0 before the first answer), for the menu's "Empty Recycle Bin".
    pub fn items(&self) -> i64 {
        self.state.map_or(0, |s| s.items)
    }

    /// The settle timer runs.
    #[cfg(test)]
    pub fn is_armed(&self) -> bool {
        self.armed
    }
}

#[cfg(test)]
mod tests;
