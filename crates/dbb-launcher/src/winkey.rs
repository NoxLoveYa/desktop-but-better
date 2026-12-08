//! The Win key state machine (§2.2, §2.3): pure; keyboard and mouse events in, a verdict out.
//!
//! The hook thread (L10) reads the keyboard facts, calls [`Machine::key`] for every event that is not its switcher's,
//! performs the verdict (swallow, inject the mask key, arm or disarm the scoped mouse hook, post the command, hold or
//! flush the type-ahead buffer) and reports the post with [`Machine::posted`]. The machine never swallows a Win key
//! event, so no key can be left logically down whatever fails.

use crate::typeahead::{KeySet, CAP};

/// `dwExtraInfo` of the mask key (`VK 0xE8`, "DBMK") the takeover injects after a Win down.
pub const MASK_TAG: usize = 0x4442_4D4B;
/// `dwExtraInfo` of the activation ladder's Alt tap ("DBLD"), `dbb_activate::LADDER_TAG`.
pub const LADDER_TAG: usize = 0x4442_4C44;
/// `dwExtraInfo` of the replayed type-ahead keys ("DBRP").
pub const REPLAY_TAG: usize = 0x4442_5250;
/// `dwExtraInfo` of the synthetic Win taps and Win+X / Win+N of `top_bar::system::send_keys` ("DBSY").
pub const SYNTH_TAG: usize = 0x4442_5359;

/// A Win hold longer than this is not "Win alone": the hold is not clean any more and the mouse hook goes.
pub const HOLD_MAX_MS: u32 = 10_000;
/// An `Open` the UI has not acknowledged after this long makes the machine `stale`.
pub const STALE_MS: u32 = 300;
/// How long keys are held after an open before they are replayed to whoever has the keyboard.
pub const TYPEAHEAD_MS: u32 = 600;

const VK_ESCAPE: u32 = 0x1B;
const VK_CONTROL: u32 = 0x11;
const VK_MENU: u32 = 0x12;
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;
const VK_LCONTROL: u32 = 0xA2;
const VK_RCONTROL: u32 = 0xA3;
const VK_LMENU: u32 = 0xA4;
const VK_RMENU: u32 = 0xA5;

/// One keyboard event. `scan` and `flags` are carried for the replay. `repeat` is a down of a key already down, `own`
/// an event injected with one of our tags. `alt` is `LLKHF_ALTDOWN`; `ctrl` and `shift` are read with
/// `GetAsyncKeyState` only for a Win down or an Esc down (the machine also treats `alt` and `ctrl` on a key down as
/// "involved" while it holds type-ahead keys, so the caller may fill them for every down). `time` is the event tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyIn {
    pub vk: u32,
    pub scan: u32,
    pub flags: u32,
    pub up: bool,
    pub repeat: bool,
    pub own: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub time: u32,
}

/// What the UI keeps in atomics (§2.4): `active`, `panel_open`, and `acked` (the last open number the UI took).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    pub active: bool,
    pub panel_open: bool,
    pub acked: u32,
}

/// A mouse event of the scoped mouse hook. Moves are not reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mouse {
    Button,
    Wheel,
}

/// What to do with the scoped `WH_MOUSE_LL` hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseHook {
    Keep,
    Arm,
    Disarm,
}

/// What started an open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    WinKey,
    CtrlEsc,
}

/// The command to post to the UI. `Open` carries the new number; `Close` the number of the last open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Open { seq: u32, trigger: Trigger },
    Close { seq: u32 },
}

/// What to do with the type-ahead buffer. `Hold`: append this (swallowed) event. `Flush`: replay the buffer; when the
/// verdict also swallows, append this event first (the buffer filled or the wait ran out on it). `Drop`: discard the
/// buffer and count the lost keys; the verdict's other fields are those of the event handled as in `Idle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ahead {
    Keep,
    Hold,
    Flush,
    Drop,
}

/// The machine's answer to one event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub swallow: bool,
    /// Inject `0xE8` down and up (tag [`MASK_TAG`]) after this event.
    pub mask: bool,
    pub mouse: MouseHook,
    pub post: Option<Cmd>,
    pub ahead: Ahead,
}

impl Verdict {
    /// Let the event through, do nothing else.
    pub const PASS: Verdict = Verdict {
        swallow: false,
        mask: false,
        mouse: MouseHook::Keep,
        post: None,
        ahead: Ahead::Keep,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    /// A Win key is down. `armed`: the scoped mouse hook was asked for and not yet disarmed.
    WinHeld {
        vk: u32,
        clean: bool,
        since: u32,
        armed: bool,
    },
    /// Ctrl+Esc was swallowed; `opened` when an `Open` was posted (and not refused) for it.
    EscHeld {
        opened: bool,
    },
    Opening {
        since: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pending {
    seq: u32,
    since: u32,
}

/// The Win key machine. Plain data: no heap, `const`-constructible.
#[derive(Clone, Debug)]
pub struct Machine {
    state: State,
    /// Number of the last `Open` produced.
    seq: u32,
    /// The last `Open` the UI has not acknowledged yet.
    pending: Option<Pending>,
    /// The `acked` seen when an `Open` went unanswered for [`STALE_MS`]; cleared by any other `acked`.
    stale: Option<u32>,
    /// Bit 0: left Win down, bit 1: right Win down (from every event that is not ours), also while `Idle`.
    wins: u8,
    /// The `time` of an `Open` produced by `key`, until `posted` reports it.
    open_wait: Option<u32>,
    /// Keys whose down the buffer holds, and how many events it holds (a mirror of the caller's buffer).
    held: KeySet,
    count: u8,
}

fn win_bit(vk: u32) -> u8 {
    match vk {
        VK_LWIN => 1,
        VK_RWIN => 2,
        _ => 0,
    }
}

const fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk,
        VK_LWIN | VK_RWIN | VK_CONTROL | VK_LCONTROL | VK_RCONTROL | VK_MENU | VK_LMENU | VK_RMENU
    )
}

impl Machine {
    pub const fn new() -> Self {
        Self {
            state: State::Idle,
            seq: 0,
            pending: None,
            stale: None,
            wins: 0,
            open_wait: None,
            held: KeySet::new(),
            count: 0,
        }
    }

    /// True while keys are being held for the panel: the caller keeps its one-shot 600 ms timer exactly while this is
    /// true (check after `key` and after `posted`).
    pub const fn is_opening(&self) -> bool {
        matches!(self.state, State::Opening { .. })
    }

    /// Runs one keyboard event.
    pub fn key(&mut self, k: KeyIn, f: Facts) -> Verdict {
        if k.own {
            return Verdict::PASS;
        }
        self.refresh(k.time, f.acked);
        let v = match self.state {
            State::Idle => self.idle(k, f),
            State::WinHeld { .. } => self.in_win_held(k, f),
            State::EscHeld { opened } => self.in_esc_held(k, f, opened),
            State::Opening { since } => self.in_opening(k, f, since),
        };
        let bit = win_bit(k.vk);
        if k.up {
            self.wins &= !bit;
        } else {
            self.wins |= bit;
        }
        v
    }

    /// Runs one event of the scoped mouse hook. `win_down` is `GetAsyncKeyState` of either Win key. Returns `Disarm`
    /// when the hook has no more use (the hold ended without the machine seeing it, or ran past [`HOLD_MAX_MS`]).
    pub fn mouse(&mut self, _m: Mouse, now: u32, win_down: bool) -> MouseHook {
        let State::WinHeld {
            vk, since, armed, ..
        } = self.state
        else {
            return MouseHook::Keep;
        };
        if !win_down {
            self.state = State::Idle;
            self.wins = 0;
            return MouseHook::Disarm;
        }
        let expired = now.wrapping_sub(since) > HOLD_MAX_MS;
        self.state = State::WinHeld {
            vk,
            clean: false,
            since,
            armed: armed && !expired,
        };
        if expired && armed {
            MouseHook::Disarm
        } else {
            MouseHook::Keep
        }
    }

    /// The type-ahead timer fired, or the UI's `FLUSH` arrived: replay what is held. `Keep` outside `Opening`.
    pub fn timer(&mut self) -> Ahead {
        if self.is_opening() {
            self.leave_opening();
            Ahead::Flush
        } else {
            Ahead::Keep
        }
    }

    /// Reports whether the `Open` of the last verdict was posted. Failed: no panel opens for that press.
    pub fn posted(&mut self, ok: bool) {
        let Some(since) = self.open_wait.take() else {
            return;
        };
        match self.state {
            State::EscHeld { .. } => self.state = State::EscHeld { opened: ok },
            _ if ok => self.enter_opening(since),
            _ => {}
        }
    }

    /// Settles `pending` and `stale` from the UI's acknowledgement (the switcher's rule, §3.3 there).
    fn refresh(&mut self, now: u32, acked: u32) {
        if self.stale.is_some_and(|at| acked != at) {
            self.stale = None;
        }
        let Some(p) = self.pending else { return };
        if acked.wrapping_sub(p.seq) as i32 >= 0 {
            self.pending = None;
        } else if now.wrapping_sub(p.since) > STALE_MS {
            self.stale = Some(acked);
            self.pending = None;
        }
    }

    fn idle(&mut self, k: KeyIn, f: Facts) -> Verdict {
        if k.up
            || k.repeat
            || !f.active
            || self.stale.is_some()
            || self.wins != 0
            || k.alt
            || k.shift
        {
            return Verdict::PASS;
        }
        match k.vk {
            VK_LWIN | VK_RWIN if !k.ctrl => {
                self.state = State::WinHeld {
                    vk: k.vk,
                    clean: true,
                    since: k.time,
                    armed: true,
                };
                Verdict {
                    mask: true,
                    mouse: MouseHook::Arm,
                    ..Verdict::PASS
                }
            }
            VK_ESCAPE if k.ctrl => {
                self.state = State::EscHeld { opened: false };
                let post = self.open_or_close(f, k.time, Trigger::CtrlEsc);
                Verdict {
                    swallow: true,
                    post: Some(post),
                    ..Verdict::PASS
                }
            }
            _ => Verdict::PASS,
        }
    }

    fn in_win_held(&mut self, k: KeyIn, f: Facts) -> Verdict {
        let State::WinHeld {
            vk,
            mut clean,
            since,
            mut armed,
        } = self.state
        else {
            return Verdict::PASS;
        };
        if k.vk == vk && !k.up && !k.repeat {
            // A new press of the same key: its up was never seen. Start over.
            self.state = State::Idle;
            self.wins &= !win_bit(vk);
            return self.idle(k, f);
        }
        let mut v = Verdict::PASS;
        if k.time.wrapping_sub(since) > HOLD_MAX_MS {
            clean = false;
            if armed {
                armed = false;
                v.mouse = MouseHook::Disarm;
            }
        }
        if k.vk != vk {
            clean = false;
        } else if k.up {
            self.state = State::Idle;
            v.mouse = MouseHook::Disarm;
            if clean {
                v.post = Some(self.open_or_close(f, k.time, Trigger::WinKey));
            }
            return v;
        }
        self.state = State::WinHeld {
            vk,
            clean,
            since,
            armed,
        };
        v
    }

    fn in_esc_held(&mut self, k: KeyIn, f: Facts, opened: bool) -> Verdict {
        if k.vk != VK_ESCAPE {
            return Verdict::PASS;
        }
        if !k.up && !k.repeat {
            // A new press of Esc: its up was never seen. Start over.
            self.state = State::Idle;
            return self.idle(k, f);
        }
        if k.up {
            self.state = State::Idle;
            if opened {
                self.enter_opening(k.time);
            }
        }
        Verdict {
            swallow: true,
            ..Verdict::PASS
        }
    }

    fn in_opening(&mut self, k: KeyIn, f: Facts, since: u32) -> Verdict {
        if !k.up && (k.alt || k.ctrl || is_modifier_vk(k.vk)) {
            self.leave_opening();
            let mut v = self.idle(k, f);
            v.ahead = Ahead::Drop;
            return v;
        }
        if (k.up || k.repeat) && !self.held.contains(k.vk) {
            return Verdict::PASS; // a key pressed before the open
        }
        if k.up {
            self.held.remove(k.vk);
        } else {
            self.held.insert(k.vk);
        }
        self.count += 1;
        let full = usize::from(self.count) >= CAP || k.time.wrapping_sub(since) >= TYPEAHEAD_MS;
        if full {
            self.leave_opening();
        }
        Verdict {
            swallow: true,
            ahead: if full { Ahead::Flush } else { Ahead::Hold },
            ..Verdict::PASS
        }
    }

    /// `Close` while the panel is open, else a new `Open`.
    fn open_or_close(&mut self, f: Facts, now: u32, trigger: Trigger) -> Cmd {
        if f.panel_open {
            return Cmd::Close { seq: self.seq };
        }
        self.seq = self.seq.wrapping_add(1).max(1);
        self.pending = Some(Pending {
            seq: self.seq,
            since: now,
        });
        self.open_wait = Some(now);
        Cmd::Open {
            seq: self.seq,
            trigger,
        }
    }

    fn enter_opening(&mut self, since: u32) {
        self.held.clear();
        self.count = 0;
        self.state = State::Opening { since };
    }

    fn leave_opening(&mut self) {
        self.held.clear();
        self.count = 0;
        self.state = State::Idle;
    }
}

impl Default for Machine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
