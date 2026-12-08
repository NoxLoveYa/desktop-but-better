//! The value types of the Win key machine: what goes in (KeyIn, Facts, Mouse) and what comes out (Verdict).

/// One keyboard event of the hook; events with `own` are passed untouched.
///
/// - `vk`, `scan`, `flags`: from `KBDLLHOOKSTRUCT` (`scan` and `flags` also feed the replay).
/// - `repeat`: the key was **already down before this event**, as read with `GetAsyncKeyState(vk) & 0x8000` before
///   the event is processed (inside a low-level hook that state is still the one before the event). It follows the
///   physical key, so a lost up costs nothing: the next press has `repeat == false` and starts over. A swallowed down
///   never reaches that state, so the hook overrides `repeat` for the key it swallowed last: a down of that key within
///   1100 ms of its previous down is a repeat (the tick refreshes on each), and the next other key's down, its up or
///   the end of the launcher's turn clears the rule.
/// - `own`: injected with one of our tags.
/// - `alt` is `LLKHF_ALTDOWN`; `ctrl` and `shift` are `GetAsyncKeyState(VK_CONTROL / VK_SHIFT) & 0x8000` before the
///   event. The caller fills all three for **every down** (an up's are not read). What the machine does with them:
///   `Idle`: a Win down with `alt` goes to Windows; with `ctrl` or `shift` it is masked without opening the panel;
///   an Esc down is Ctrl+Esc only with `ctrl` and without `alt` and `shift`. `WinHeld` and `EscHeld`: unused (any
///   other key spoils the hold). `Opening`: a down with `alt` or `ctrl` ends the wait (a shortcut), except while AltGr
///   is held (it sets both); `shift` is unused.
/// - `wins_down`: which Win keys were **physically down before this event**, read like `repeat` with
///   `GetAsyncKeyState(VK_LWIN)` (bit 0, value 1) and `GetAsyncKeyState(VK_RWIN)` (bit 1, value 2) `& 0x8000`. The
///   caller fills it for **every down**. The machine does not remember Win keys itself, so a lost Win up costs nothing:
///   `Idle` takes a Win down or Ctrl+Esc only while this is 0, whatever happened to the other key's up.
/// - `time` is the event tick.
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
    pub wins_down: u8,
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

/// What to do with the scoped `WH_MOUSE_LL` hook. `Arm` and `Disarm` are idempotent for the caller.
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

/// Where the mask key of a held Win key may be sent (`docs/start-launcher.md` 2.1, "Strategies"). The machine never
/// swallows a Win event; the caller may, for the `Up` of a hold, replace the real up by its own injected one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap {
    /// Not the start or the end of a Win hold.
    No,
    /// This Win down starts a hold (the machine is in `WinHeld`): the mask of `mask` may wait for the matching up. Also
    /// Ctrl+Win and Shift+Win, which start a hold that never opens a panel (and arms no mouse hook).
    Down,
    /// This is the up of the held Win key, whether the hold was clean or not (a mouse click or a hold past
    /// `HOLD_MAX_MS` spoil it, but it still ends here), as long as no other key went down during the hold: if the
    /// caller put the mask off, it is owed now, and the caller may replace this up by `mask key, same up` (never lose
    /// it: when its own `SendInput` fails the real up passes). A hold with another key down (Win+E, Win+Shift+S) ends
    /// with `No`: Windows runs a shortcut, so its real up passes untouched. A `Down` is closed by at most one `Up`.
    Up,
}

/// The machine's answer to one event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub swallow: bool,
    /// Inject `0xE8` down and up (tag [`MASK_TAG`]) after this event.
    pub mask: bool,
    pub tap: Tap,
    pub mouse: MouseHook,
    pub post: Option<Cmd>,
    pub ahead: Ahead,
}

impl Verdict {
    /// Let the event through, do nothing else.
    pub const PASS: Verdict = Verdict {
        swallow: false,
        mask: false,
        tap: Tap::No,
        mouse: MouseHook::Keep,
        post: None,
        ahead: Ahead::Keep,
    };
}
