//! The Win key state machine (§2.2, §2.3): pure; keyboard and mouse events in, a verdict out.
//!
//! The hook thread (L10) reads the keyboard facts, calls [`Machine::key`] for every event that is not its switcher's,
//! performs the verdict (swallow, inject the mask key, arm or disarm the scoped mouse hook, post the command, hold or
//! flush the type-ahead buffer) and reports the post with [`Machine::posted`]. The machine never swallows a Win key
//! event, so no key can be left logically down whatever fails.
//!
//! Contract for the caller:
//! - `MouseHook::Arm` and `MouseHook::Disarm` must be idempotent: the machine may repeat either (a `Disarm` in every
//!   state but an armed hold is the safety net against a leaked hook).
//! - The hook thread keeps one `Machine` for its whole life across hook restarts and builds it with
//!   [`Machine::with_seq`] from the last sequence number it produced, so a restarted thread never counts below the
//!   UI's last acknowledgement.
//! - `Verdict::tap` lets the caller move the mask of a held Win key from its down to its up (`Tap::Down`, `Tap::Up`).
//!   The machine's own verdict never changes: it still never swallows a Win event, and `mask` is still set on the down.
//!   `Tap::Up` marks the up of a hold in which no other key went down (a shortcut such as Win+E keeps its real up). A
//!   caller that replaces the up by its own injected one must pass the real up when that injection fails.
//! - [`MASK_TAG`] and [`LADDER_TAG`] must equal `switcher::rules`'s mask tag and `dbb_activate::LADDER_TAG`
//!   (L10 asserts it in a test).

use crate::typeahead::{KeySet, CAP};

mod space;
mod types;

pub use types::{Ahead, Cmd, Facts, KeyIn, Mouse, MouseHook, Tap, Trigger, Verdict};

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
const VK_SHIFT: u32 = 0x10;
const VK_LSHIFT: u32 = 0xA0;
const VK_RSHIFT: u32 = 0xA1;
const VK_CONTROL: u32 = 0x11;
const VK_MENU: u32 = 0x12;
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;
const VK_LCONTROL: u32 = 0xA2;
const VK_RCONTROL: u32 = 0xA3;
const VK_LMENU: u32 = 0xA4;
const VK_RMENU: u32 = 0xA5;
/// The scan code of the left Ctrl that Windows adds before an AltGr (right Alt) down.
const FAKE_LCTRL_SCAN: u32 = 0x21D;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    /// A Win key is down. `armed`: the scoped mouse hook was asked for and not yet disarmed (a Ctrl+Win or Shift+Win
    /// hold never is). `clean`: nothing spoiled the hold for the panel (it is the only one that may post). `chord`:
    /// another key went down during the hold, so Windows has a shortcut to run and the up is left alone.
    WinHeld {
        vk: u32,
        clean: bool,
        chord: bool,
        since: u32,
        armed: bool,
    },
    /// Ctrl+Esc was swallowed; `opened` when an `Open` was posted (and not refused) for it.
    EscHeld {
        opened: bool,
    },
    /// Keys are held for the panel of open number `seq`.
    Opening {
        since: u32,
        seq: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pending {
    seq: u32,
    since: u32,
}

/// The Win key machine. Plain data: no heap, `const`-constructible.
#[derive(Clone, Copy, Debug)]
pub struct Machine {
    state: State,
    /// Number of the last `Open` produced.
    seq: u32,
    /// The last `Open` the UI has not acknowledged yet.
    pending: Option<Pending>,
    /// The `acked` seen when an `Open` went unanswered for [`STALE_MS`]; cleared by any other `acked`.
    stale: Option<u32>,
    /// The last post failed: the next Win down goes to Windows (one shot).
    skip_win: bool,
    /// The `time` of an `Open` produced by `key`, until `posted` reports it.
    open_wait: Option<u32>,
    /// Keys whose down the buffer holds, and how many events it holds (a mirror of the caller's buffer).
    held: KeySet,
    count: u8,
    /// A Space down was swallowed for Win+Space and its up has not come yet (`space.rs`).
    space: bool,
}

const fn is_win_vk(vk: u32) -> bool {
    matches!(vk, VK_LWIN | VK_RWIN)
}

/// The `KeyIn::wins_down` bit of a Win key (0 for any other key).
const fn win_bit(vk: u32) -> u8 {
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

/// Shift is not in [`is_modifier_vk`]: typing holds it like any key, it is no shortcut of its own (§2.2).
const fn is_shift_vk(vk: u32) -> bool {
    matches!(vk, VK_SHIFT | VK_LSHIFT | VK_RSHIFT)
}

impl Machine {
    pub const fn new() -> Self {
        Self::with_seq(0)
    }

    /// A machine whose next `Open` is numbered `last_seq + 1` (at least 1): the hook thread keeps the last number across
    /// hook restarts, as the switcher's `Machine::new(LAST_SESSION)` does.
    pub const fn with_seq(last_seq: u32) -> Self {
        Self {
            state: State::Idle,
            seq: last_seq,
            pending: None,
            stale: None,
            skip_win: false,
            open_wait: None,
            held: KeySet::new(),
            count: 0,
            space: false,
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
        if let Some(v) = self.swallowed_space(&k) {
            return v;
        }
        match self.state {
            State::Idle => self.idle(k, f),
            State::WinHeld { .. } => self.in_win_held(k, f),
            State::EscHeld { opened } => self.in_esc_held(k, f, opened),
            State::Opening { since, .. } => self.in_opening(k, f, since),
        }
    }

    /// Runs one event of the scoped mouse hook. `win_down` is `GetAsyncKeyState` of either Win key. Returns `Disarm`
    /// whenever the hook has no use: in every state but an armed hold, when the hold ended without the machine seeing
    /// it, and when it ran past [`HOLD_MAX_MS`]. The caller's `Disarm` is idempotent.
    pub fn mouse(&mut self, _m: Mouse, now: u32, win_down: bool) -> MouseHook {
        let State::WinHeld {
            vk,
            chord,
            since,
            armed: true,
            ..
        } = self.state
        else {
            return MouseHook::Disarm;
        };
        if !win_down {
            self.state = State::Idle;
            return MouseHook::Disarm;
        }
        let expired = now.wrapping_sub(since) > HOLD_MAX_MS;
        self.state = State::WinHeld {
            vk,
            clean: false,
            chord,
            since,
            armed: !expired,
        };
        if expired {
            MouseHook::Disarm
        } else {
            MouseHook::Keep
        }
    }

    /// The type-ahead timer fired: replay what is held. `Keep` outside `Opening`. The caller's timer exists only while
    /// [`Machine::is_opening`], so it always belongs to the current open.
    pub fn timer(&mut self) -> Ahead {
        if self.is_opening() {
            self.leave_opening();
            Ahead::Flush
        } else {
            Ahead::Keep
        }
    }

    /// The UI's `FLUSH` for open number `seq` arrived: replay what is held. A flush that belongs to an earlier open
    /// (it arrives late, after a newer open began) is ignored: `Keep`.
    pub fn flush(&mut self, seq: u32) -> Ahead {
        match self.state {
            State::Opening { seq: open, .. } if open == seq => {
                self.leave_opening();
                Ahead::Flush
            }
            _ => Ahead::Keep,
        }
    }

    /// Reports whether the `Open` of the last verdict was posted. Failed: no panel opens for that press, the open is
    /// forgotten (never `stale`) and the next Win down goes to Windows, once.
    pub fn posted(&mut self, ok: bool) {
        let Some(since) = self.open_wait.take() else {
            return;
        };
        self.skip_win = !ok;
        if !ok {
            self.pending = None;
        }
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
        if k.up || k.repeat || !f.active || self.stale.is_some() || k.wins_down != 0 || k.alt {
            return Verdict::PASS;
        }
        match k.vk {
            VK_LWIN | VK_RWIN => self.win_down(k),
            VK_ESCAPE if k.ctrl && !k.shift => {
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

    /// A Win down in `Idle` that the machine may take.
    fn win_down(&mut self, k: KeyIn) -> Verdict {
        if std::mem::take(&mut self.skip_win) {
            return Verdict::PASS;
        }
        // Ctrl+Win, Shift+Win: a hold like any other (masked, the mask may wait for the up), but never a panel (§2.2,
        // §2.10) and no scoped mouse hook.
        let plain = !(k.ctrl || k.shift);
        self.state = State::WinHeld {
            vk: k.vk,
            clean: plain,
            chord: false,
            since: k.time,
            armed: plain,
        };
        Verdict {
            mask: true,
            tap: Tap::Down,
            mouse: if plain {
                MouseHook::Arm
            } else {
                MouseHook::Keep
            },
            ..Verdict::PASS
        }
    }

    /// The up of the held Win key was never seen: handle `k` as in `Idle`. The hook that was armed for the lost hold
    /// goes unless `k` arms it again.
    fn start_over(&mut self, k: KeyIn, f: Facts, armed: bool) -> Verdict {
        self.state = State::Idle;
        let mut v = self.idle(k, f);
        if armed && v.mouse != MouseHook::Arm {
            v.mouse = MouseHook::Disarm;
        }
        v
    }

    fn in_win_held(&mut self, k: KeyIn, f: Facts) -> Verdict {
        let State::WinHeld {
            vk,
            mut clean,
            mut chord,
            since,
            mut armed,
        } = self.state
        else {
            return Verdict::PASS;
        };
        let lost = k.vk == vk || k.wins_down & win_bit(vk) == 0;
        if is_win_vk(k.vk) && !k.up && !k.repeat && lost {
            // A new press of the same key, or of the other Win key while the held one is physically up: the up of
            // the held key was never seen. Start over; the hook that was armed for the lost hold goes unless the new
            // press arms it again.
            return self.start_over(k, f, armed);
        }
        if !k.up && !k.repeat && k.wins_down & win_bit(vk) == 0 {
            // Another key goes down while the held Win key is physically up: its up was never seen (an armed hold
            // too, when the mouse hook has not met it yet). Start over.
            return self.start_over(k, f, armed);
        }
        let mut v = Verdict::PASS;
        if k.time.wrapping_sub(since) > HOLD_MAX_MS {
            clean = false;
            if armed {
                armed = false;
                v.mouse = MouseHook::Disarm;
            }
        }
        if self.takes_space(&k, f, clean, chord) {
            // Win+Space: Windows never sees the Space; the hold stays a clean tap and opens at the Win up.
            self.space = true;
            v.swallow = true;
            return v;
        }
        if k.vk != vk {
            // The up of another key (one held from before Win, W in a game) says nothing about this hold: only a
            // down spoils it.
            if !k.up {
                clean = false;
                // A modifier is no shortcut by itself (a bare Win+Shift tap has no Windows action): only a key that
                // is not a modifier makes the hold a chord.
                chord |= !k.repeat && !is_modifier_vk(k.vk) && !is_shift_vk(k.vk);
            }
        } else if k.up {
            self.state = State::Idle;
            v.mouse = MouseHook::Disarm;
            // A hold with a shortcut keeps its real up: Windows has no Start to open for it.
            if !chord {
                v.tap = Tap::Up;
            }
            if clean && f.active {
                v.post = Some(self.open_or_close(f, k.time, Trigger::WinKey));
            }
            return v;
        }
        self.state = State::WinHeld {
            vk,
            clean,
            chord,
            since,
            armed,
        };
        v
    }

    fn in_esc_held(&mut self, k: KeyIn, f: Facts, opened: bool) -> Verdict {
        if k.vk != VK_ESCAPE {
            if !k.up && !k.repeat && (is_win_vk(k.vk) || !is_modifier_vk(k.vk)) {
                if opened && !is_win_vk(k.vk) {
                    // Esc roll-over: the panel was opened for this Ctrl+Esc, so this first typed key belongs to it.
                    self.enter_opening(k.time);
                    return self.in_opening(k, f, k.time);
                }
                // A fresh Win or typing key while Esc is "down": its up was lost. Start over.
                self.state = State::Idle;
                return self.idle(k, f);
            }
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
        if self.ends_wait(&k) {
            self.leave_opening();
            let mut v = self.idle(k, f);
            v.ahead = Ahead::Drop;
            if let State::WinHeld {
                clean, armed: true, ..
            } = &mut self.state
            {
                // A Win tap while the panel is not open yet must not post a second `Open`; with the panel open it
                // is a plain tap and closes it.
                *clean = f.panel_open;
            }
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

    /// Whether `k` is a shortcut, not typing: a fresh down of Win, Alt or Ctrl, or of a key with Alt or Ctrl held.
    /// A repeat never counts (the Ctrl of Ctrl+Esc may still repeat). AltGr is character input: the fake left Ctrl
    /// that Windows sends first (scan `0x21D`) and the right Alt after it are held like typing keys, and while either is
    /// held the `alt` and `ctrl` flags of the keys typed with it are ignored. A right Alt without that fake Ctrl is a
    /// plain Alt.
    fn ends_wait(&self, k: &KeyIn) -> bool {
        if k.up || k.repeat {
            return false;
        }
        let altgr = self.held.contains(VK_LCONTROL) || self.held.contains(VK_RMENU);
        match k.vk {
            VK_LCONTROL if k.scan == FAKE_LCTRL_SCAN => false,
            VK_RMENU if altgr => false,
            vk => is_modifier_vk(vk) || ((k.alt || k.ctrl) && !altgr),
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
        self.state = State::Opening {
            since,
            seq: self.seq,
        };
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
