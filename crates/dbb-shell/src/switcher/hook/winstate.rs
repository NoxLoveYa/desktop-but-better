//! The Win key machine and its type-ahead buffer as the hook thread holds them: the machine's verdict plus what to do
//! with the buffer, and when the 600 ms timer runs. Plain data and no Windows calls, so the glue between the machine and
//! the buffer is tested without a hook (`docs/start-launcher.md` 2.2, 2.8).

use dbb_launcher::typeahead::Buffer;
use dbb_launcher::winkey::{Ahead, Facts, KeyIn, Machine, Mouse, MouseHook, Verdict};

use super::replay::{apply, Held};

/// What the thread does about its one-shot type-ahead timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TimerAct {
    Nothing,
    Start,
    Stop,
}

/// The machine's answer to one event, and what the buffer made of its `ahead`.
#[derive(Clone, Copy)]
pub(super) struct Stepped {
    pub verdict: Verdict,
    pub held: Held,
}

/// What the hook thread keeps for the launcher.
pub(super) struct WinState {
    machine: Machine,
    buffer: Buffer,
    /// A thread timer exists (the thread keeps it exactly while the machine is `Opening`).
    timer: bool,
    /// The machine saw an event while `active` and was not given back since: it runs even after `active` went false, so
    /// a hold or a type-ahead in progress ends by its own rules. Until then the machine is skipped (no syscalls per key).
    engaged: bool,
}

impl WinState {
    /// A machine whose next open is numbered `last_seq + 1`.
    pub(super) const fn new(last_seq: u32) -> Self {
        Self {
            machine: Machine::with_seq(last_seq),
            buffer: Buffer::new(),
            timer: false,
            engaged: false,
        }
    }

    /// The machine must see the next event: the launcher is active, or it still holds something from when it was.
    pub(super) fn runs(&self, active: bool) -> bool {
        active || self.engaged
    }

    /// Runs one event; a swallowed event the verdict says to hold or flush goes into the buffer.
    pub(super) fn key(&mut self, k: KeyIn, f: Facts) -> Stepped {
        self.engaged = true;
        let verdict = self.machine.key(k, f);
        let held = apply(
            &mut self.buffer,
            verdict.ahead,
            verdict.swallow.then_some(k),
        );
        Stepped { verdict, held }
    }

    /// The real result of the `Open` post of the last verdict.
    pub(super) fn posted(&mut self, ok: bool) {
        self.machine.posted(ok);
    }

    /// The scoped mouse hook's event (see [`Machine::mouse`]).
    pub(super) fn mouse(&mut self, m: Mouse, now: u32, win_down: bool) -> MouseHook {
        self.machine.mouse(m, now, win_down)
    }

    /// The 600 ms timer fired.
    pub(super) fn on_timer(&mut self) -> Held {
        let ahead = self.machine.timer();
        apply(&mut self.buffer, ahead, None)
    }

    /// The UI's `FLUSH` of open number `seq` arrived.
    pub(super) fn on_flush(&mut self, seq: u32) -> Held {
        let ahead = self.machine.flush(seq);
        apply(&mut self.buffer, ahead, None)
    }

    /// The timer's state against the machine's: start it when keys are being held, stop it when they are not.
    pub(super) fn timer_act(&self) -> TimerAct {
        match (self.machine.is_opening(), self.timer) {
            (true, false) => TimerAct::Start,
            (false, true) => TimerAct::Stop,
            _ => TimerAct::Nothing,
        }
    }

    /// The thread did what [`timer_act`](Self::timer_act) said.
    pub(super) fn set_timer(&mut self, on: bool) {
        self.timer = on;
    }

    /// The launcher gives the keyboard back (it went inactive, or the hook goes): the held keys are replayed, the machine
    /// starts over, numbering from `last_seq`. The caller removes the timer (its flag is off now) and the mouse hook.
    pub(super) fn give_back(&mut self, last_seq: u32) -> Held {
        let held = apply(&mut self.buffer, Ahead::Flush, None);
        *self = Self::new(last_seq);
        held
    }

    #[cfg(test)]
    pub(super) fn is_opening(&self) -> bool {
        self.machine.is_opening()
    }

    #[cfg(test)]
    pub(super) fn engaged(&self) -> bool {
        self.engaged
    }
}

#[cfg(test)]
mod tests;
