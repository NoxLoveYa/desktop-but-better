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

/// The longest time between two downs of one auto-repeating key: the longest keyboard delay (about 1000 ms) and a margin.
/// A down of the same key later than this is a new press, even when its up was lost.
const REPEAT_WINDOW_MS: u32 = 1100;

/// What the hook thread keeps for the launcher.
pub(super) struct WinState {
    machine: Machine,
    buffer: Buffer,
    /// The last swallowed down, `(vk, tick)`. `GetAsyncKeyState` never learns of a swallowed down, so the auto-repeat of
    /// such a key reads as a first press there: this says it is a repeat. Windows repeats only the key pressed last, so
    /// one entry is enough; the tick bounds it, so a lost up costs no later press.
    last: Option<(u32, u32)>,
    /// The machine asked for the scoped mouse hook and has not asked to remove it: a mirror of its armed hold, so the
    /// thread installs the hook only for a hold that is still on when `ARM_MOUSE` reaches its loop.
    mouse_armed: bool,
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
            last: None,
            mouse_armed: false,
            timer: false,
            engaged: false,
        }
    }

    /// The machine must see the next event: the launcher is active, or it still holds something from when it was (a
    /// Win+Space whose Space is still down: its repeats and up must not pass alone).
    pub(super) fn runs(&self, active: bool) -> bool {
        active || self.engaged || self.machine.swallows_space()
    }

    /// Runs one event; a swallowed event the verdict says to hold or flush goes into the buffer. A down of the key this
    /// thread swallowed last, within [`REPEAT_WINDOW_MS`] of that key's previous down, is a repeat, whatever the caller
    /// read from the system.
    pub(super) fn key(&mut self, mut k: KeyIn, f: Facts) -> Stepped {
        // Only a launcher that is active puts the machine in charge: a run that exists for a swallowed Space alone (after
        // a give-back) must not keep the machine running on every key until the next sync.
        self.engaged |= f.active;
        let repeats = !k.up
            && self.last.is_some_and(|(vk, tick)| {
                vk == k.vk && k.time.wrapping_sub(tick) <= REPEAT_WINDOW_MS
            });
        k.repeat |= repeats;
        let verdict = self.machine.key(k, f);
        // Windows repeats only the key pressed last: this key's up, or a fresh down of another key that passes, ends the
        // repeat. The up of any other key (the Win key, a modifier) does not: the held key goes on repeating.
        let ends = if k.up {
            self.last.is_some_and(|(vk, _)| vk == k.vk)
        } else {
            !(repeats || verdict.swallow)
        };
        if ends {
            self.last = None;
        } else if !k.up {
            self.last = Some((k.vk, k.time));
        }
        self.note_mouse(verdict.mouse);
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
        let answer = self.machine.mouse(m, now, win_down);
        self.note_mouse(answer);
        answer
    }

    fn note_mouse(&mut self, hook: MouseHook) {
        match hook {
            MouseHook::Arm => self.mouse_armed = true,
            MouseHook::Disarm => self.mouse_armed = false,
            MouseHook::Keep => {}
        }
    }

    /// The machine is in a hold that asked for the scoped mouse hook and was not told to drop it.
    pub(super) fn mouse_wanted(&self) -> bool {
        self.mouse_armed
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

    /// The launcher gives the keyboard back (it went inactive, or the hook goes): the held keys come out to be replayed
    /// (the caller drops and counts them when a fullscreen app is in front, `docs/start-launcher.md` 2.7), the machine
    /// starts over, numbering from `last_seq`; so does the last swallowed key, except a Win+Space Space that is still
    /// down: its repeats and up stay swallowed. The caller removes the timer (its flag is off now) and the mouse hook.
    pub(super) fn give_back(&mut self, last_seq: u32) -> Held {
        let held = apply(&mut self.buffer, Ahead::Flush, None);
        let space = self.machine.swallows_space();
        let last = self.last.filter(|_| space);
        *self = Self::new(last_seq);
        self.machine = Machine::with_seq(last_seq).keeping_space(space);
        self.last = last;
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
