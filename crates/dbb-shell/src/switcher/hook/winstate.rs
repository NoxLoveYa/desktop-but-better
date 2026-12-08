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

/// The virtual keys whose down this thread swallowed and has not seen released: a bit for each of the 256 codes, in fixed
/// storage (the procedure never allocates).
#[derive(Clone, Copy, Default)]
struct KeySet([u64; 4]);

impl KeySet {
    const fn new() -> Self {
        Self([0; 4])
    }

    fn contains(&self, vk: u32) -> bool {
        self.0[(vk as usize >> 6) & 3] & (1 << (vk & 63)) != 0
    }

    fn set(&mut self, vk: u32, on: bool) {
        let (word, bit) = ((vk as usize >> 6) & 3, 1u64 << (vk & 63));
        if on {
            self.0[word] |= bit;
        } else {
            self.0[word] &= !bit;
        }
    }
}

/// What the hook thread keeps for the launcher.
pub(super) struct WinState {
    machine: Machine,
    buffer: Buffer,
    /// Downs this thread swallowed whose up it has not seen. `GetAsyncKeyState` never learns of a swallowed down, so
    /// the auto-repeat of such a key reads as a first press there: this set is what says it is a repeat.
    swallowed: KeySet,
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
            swallowed: KeySet::new(),
            mouse_armed: false,
            timer: false,
            engaged: false,
        }
    }

    /// The machine must see the next event: the launcher is active, or it still holds something from when it was.
    pub(super) fn runs(&self, active: bool) -> bool {
        active || self.engaged
    }

    /// Runs one event; a swallowed event the verdict says to hold or flush goes into the buffer. A down of a key this
    /// thread swallowed before and has not seen released is a repeat, whatever the caller read from the system.
    pub(super) fn key(&mut self, mut k: KeyIn, f: Facts) -> Stepped {
        self.engaged = true;
        k.repeat |= !k.up && self.swallowed.contains(k.vk);
        let verdict = self.machine.key(k, f);
        // A swallowed down is remembered until the key's up (any up, swallowed or not).
        if k.up {
            self.swallowed.set(k.vk, false);
        } else if verdict.swallow {
            self.swallowed.set(k.vk, true);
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

    /// The launcher gives the keyboard back (it went inactive, or the hook goes): the held keys are replayed (`replay`)
    /// or dropped and counted (a fullscreen app is in front: nothing is injected there, `docs/start-launcher.md` 2.7),
    /// the machine starts over, numbering from `last_seq`; so does the set of swallowed keys. The caller removes the
    /// timer (its flag is off now) and the mouse hook.
    pub(super) fn give_back(&mut self, last_seq: u32, replay: bool) -> Held {
        let ahead = if replay { Ahead::Flush } else { Ahead::Drop };
        let held = apply(&mut self.buffer, ahead, None);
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
