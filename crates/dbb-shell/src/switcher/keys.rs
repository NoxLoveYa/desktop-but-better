//! The key machine of the Alt+Tab switcher (`docs/window-switching.md` 3.3): pure. A key event comes in; whether to
//! swallow it and what to tell the UI comes out. The hook procedure (`hook.rs`) reads the event and runs this; nothing
//! here calls Windows, allocates or waits.
//!
//! Alt comes from the event itself (`LLKHF_ALTDOWN`), so there is no Alt state of ours that can drift. The UI writes two
//! numbers the machine reads: the last session it took (`acked`) and the last session it closed (`ended`).

/// A UI that has not taken a session this long after the first Tab hands Alt+Tab back to Windows.
pub const STALE_MS: u32 = 300;

pub const VK_TAB: u32 = 0x09;
pub const VK_RETURN: u32 = 0x0D;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_END: u32 = 0x23;
pub const VK_HOME: u32 = 0x24;
pub const VK_LEFT: u32 = 0x25;
pub const VK_UP: u32 = 0x26;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_DOWN: u32 = 0x28;
pub const VK_DELETE: u32 = 0x2E;
pub const VK_W: u32 = 0x57;
/// The "menu mask key": a virtual key Windows leaves unassigned. The hook sends it once, with Alt held, when it swallows
/// the first Tab of a session, so Alt's release is no longer a lone Alt and opens no menu in the app that has the focus.
/// Not while a fullscreen app is in front: nothing is injected there (`hook::decide::settle`).
pub const MASK_VK: u16 = 0xE8;
const VK_SHIFT: u32 = 0x10;
const VK_CONTROL: u32 = 0x11;
const VK_MENU: u32 = 0x12;
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;
const VK_LSHIFT: u32 = 0xA0;
const VK_RSHIFT: u32 = 0xA1;
const VK_LCONTROL: u32 = 0xA2;
const VK_RCONTROL: u32 = 0xA3;
const VK_LMENU: u32 = 0xA4;
const VK_RMENU: u32 = 0xA5;

/// One keyboard event as the hook reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Key {
    /// The virtual-key code (`KBDLLHOOKSTRUCT::vkCode`).
    pub vk: u32,
    /// Key up (`LLKHF_UP`).
    pub up: bool,
    /// Alt is down for this event (`LLKHF_ALTDOWN`).
    pub alt: bool,
    /// Shift, Ctrl, a Windows key held. The hook reads them (`GetAsyncKeyState`) for a Tab press only: the machine
    /// reads them for nothing else.
    pub shift: bool,
    pub ctrl: bool,
    pub win: bool,
    /// `GetTickCount` of the event's moment.
    pub now: u32,
    /// One of our own injected keys (the hook's mask key, [`MASK_VK`], or the Alt and Ctrl tap of the activation ladder, sent
    /// while `dbb_activate::injecting()`): the machine never sees it. Keys other programs inject (a macro tool, a mouse
    /// button mapped to Alt+Tab) are not this: they are handled like typed ones.
    pub injected: bool,
}

/// What the UI has told us, read from two atomics at every event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiState {
    /// The last session number the UI took (also a stale one: it acknowledges those, too).
    pub acked: u32,
    /// The last session number the UI closed (a click, Esc in its window, focus lost).
    pub ended: u32,
}

/// What a post to the UI says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// A session starts. `reverse`: the first press was Shift+Tab. The post's `tick` is the time of that press: the
    /// UI ignores (but acknowledges) an `Open` older than [`STALE_MS`].
    Open {
        reverse: bool,
    },
    Next,
    Prev,
    /// Alt was released: switch to the selected window.
    Commit,
    /// A key of an open session: Esc, an arrow, Home, End, Enter, Delete, W.
    Key(u32),
}

/// A message for the UI window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Post {
    pub cmd: Cmd,
    /// The session the command belongs to.
    pub session: u32,
    /// `GetTickCount` of the key that caused it.
    pub tick: u32,
}

const CODE_OPEN: u32 = 1;
const CODE_NEXT: u32 = 2;
const CODE_PREV: u32 = 3;
const CODE_COMMIT: u32 = 4;
const CODE_KEY: u32 = 5;

// One message carries a session, a command code, an argument and a tick: 4 x 32 bits in two pointer-sized words.
const _: () = assert!(usize::BITS >= 64);

impl Post {
    /// The `wParam` and `lParam` of the message (`msgs`' `WM_APP + 0x80`): `wParam` = session | code << 32, `lParam` =
    /// tick | argument << 32 (the key code of `Key`, 1 for a reverse `Open`).
    pub fn encode(&self) -> (usize, isize) {
        let (code, arg) = match self.cmd {
            Cmd::Open { reverse } => (CODE_OPEN, u32::from(reverse)),
            Cmd::Next => (CODE_NEXT, 0),
            Cmd::Prev => (CODE_PREV, 0),
            Cmd::Commit => (CODE_COMMIT, 0),
            Cmd::Key(vk) => (CODE_KEY, vk),
        };
        let w = self.session as usize | (code as usize) << 32;
        let l = (self.tick as u64 | u64::from(arg) << 32) as isize;
        (w, l)
    }

    /// The post a message carries; `None` for a code this build does not know.
    pub fn decode(w: usize, l: isize) -> Option<Post> {
        let (session, code) = (w as u32, (w as u64 >> 32) as u32);
        let (tick, arg) = (l as u32, ((l as u64) >> 32) as u32);
        let cmd = match code {
            CODE_OPEN => Cmd::Open { reverse: arg != 0 },
            CODE_NEXT => Cmd::Next,
            CODE_PREV => Cmd::Prev,
            CODE_COMMIT => Cmd::Commit,
            CODE_KEY => Cmd::Key(arg),
            _ => return None,
        };
        Some(Post { cmd, session, tick })
    }
}

/// What the hook does with one event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// Do not pass the event on (the hook returns 1).
    pub swallow: bool,
    /// Tell the UI.
    pub post: Option<Post>,
    /// Send the mask key ([`MASK_VK`], down and up) now: true for the swallowed Tab that opens a session, nothing else.
    /// The hook still skips it when the post failed or a fullscreen app is in front.
    pub mask: bool,
}

impl Verdict {
    const PASS: Verdict = Verdict {
        swallow: false,
        post: None,
        mask: false,
    };
    const SWALLOW: Verdict = Verdict {
        swallow: true,
        post: None,
        mask: false,
    };

    fn swallow_and(session: u32, cmd: Cmd, tick: u32) -> Verdict {
        Verdict {
            swallow: true,
            post: Some(Post { cmd, session, tick }),
            mask: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    /// A session was opened at `since` (a tick).
    Open {
        since: u32,
    },
}

/// The machine. One per hook; the hook thread owns it.
#[derive(Clone, Copy, Debug)]
pub struct Machine {
    state: State,
    /// The number of the last session opened.
    session: u32,
    /// The UI did not answer in time: the value `acked` had then. Alt+Tab is Windows' until `acked` changes.
    stale: Option<u32>,
}

fn is_modifier(vk: u32) -> bool {
    matches!(
        vk,
        VK_SHIFT
            | VK_CONTROL
            | VK_MENU
            | VK_LWIN
            | VK_RWIN
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_LMENU
            | VK_RMENU
    )
}

fn is_alt(vk: u32) -> bool {
    matches!(vk, VK_MENU | VK_LMENU | VK_RMENU)
}

/// The keys of an open session that the UI handles (Esc cancels, the others move, switch or close).
pub fn is_session_key(vk: u32) -> bool {
    matches!(
        vk,
        VK_ESCAPE
            | VK_LEFT
            | VK_RIGHT
            | VK_UP
            | VK_DOWN
            | VK_HOME
            | VK_END
            | VK_RETURN
            | VK_DELETE
            | VK_W
    )
}

impl Machine {
    /// A machine in `Idle`. `last_session`: the highest session number the UI may have seen (a new machine after a
    /// restarted thread must not reuse a number the UI's atomics still hold).
    pub const fn new(last_session: u32) -> Self {
        Self {
            state: State::Idle,
            session: last_session,
            stale: None,
        }
    }

    /// Back to `Idle` (the hook was installed anew: no session can still be open on it).
    pub fn reset(&mut self) {
        self.state = State::Idle;
    }

    /// True while a session is open and the machine swallows keys.
    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        matches!(self.state, State::Open { .. })
    }

    /// True after the UI failed to answer: Alt+Tab is Windows' until the UI takes a later session.
    #[cfg(test)]
    pub fn is_stale(&self) -> bool {
        self.stale.is_some()
    }

    /// The number of the last session opened.
    #[cfg(test)]
    pub fn session(&self) -> u32 {
        self.session
    }

    /// Runs one event.
    pub fn step(&mut self, k: Key, ui: UiState) -> Verdict {
        if k.injected {
            // Our own mask key: not input, no state to move.
            return Verdict::PASS;
        }
        if self.stale.is_some_and(|at| ui.acked != at) {
            self.stale = None;
        }
        if let State::Open { since } = self.state {
            if ui.ended == self.session {
                // The UI closed it (a click, Esc, focus lost): this key starts from `Idle`.
                self.state = State::Idle;
            } else if ui.acked != self.session && k.now.wrapping_sub(since) > STALE_MS {
                // The UI never took this session: give up and let this key reach Windows, so the next Tab with Alt
                // still held opens Windows' switcher.
                self.state = State::Idle;
                self.stale = Some(ui.acked);
                return Verdict::PASS;
            } else {
                return self.open(k);
            }
        }
        self.idle(k)
    }

    fn idle(&mut self, k: Key) -> Verdict {
        let starts = !k.up && k.vk == VK_TAB && k.alt && !k.ctrl && !k.win && self.stale.is_none();
        if !starts {
            return Verdict::PASS;
        }
        self.session = self.session.wrapping_add(1).max(1);
        self.state = State::Open { since: k.now };
        Verdict {
            // The app in front has Alt down and gets no Tab: without a key in between, Alt's release opens its menu.
            mask: true,
            ..Verdict::swallow_and(self.session, Cmd::Open { reverse: k.shift }, k.now)
        }
    }

    fn open(&mut self, k: Key) -> Verdict {
        if is_modifier(k.vk) {
            // A modifier is never swallowed: other programs keep a true key state. Alt's release ends the session.
            if k.up && is_alt(k.vk) {
                self.state = State::Idle;
                return Verdict {
                    swallow: false,
                    post: Some(Post {
                        cmd: Cmd::Commit,
                        session: self.session,
                        tick: k.now,
                    }),
                    mask: false,
                };
            }
            return Verdict::PASS;
        }
        if k.up {
            return Verdict::SWALLOW;
        }
        let cmd = match k.vk {
            VK_TAB if k.shift => Cmd::Prev,
            VK_TAB => Cmd::Next,
            vk if is_session_key(vk) => Cmd::Key(vk),
            _ => return Verdict::SWALLOW,
        };
        Verdict::swallow_and(self.session, cmd, k.now)
    }
}

#[cfg(test)]
mod tests;
