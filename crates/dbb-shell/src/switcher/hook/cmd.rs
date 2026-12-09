//! The launcher's command in a window message (`docs/start-launcher.md` 2.9): `wParam` = open number | code << 32,
//! `lParam` = the tick of the key that caused it. Pure.

use dbb_launcher::winkey::{Cmd, Trigger};

const CODE_OPEN_WIN: u32 = 1;
const CODE_OPEN_ESC: u32 = 2;
const CODE_CLOSE: u32 = 3;

// A number, a code and a tick in two pointer-sized words (as the switcher's post).
const _: () = assert!(usize::BITS >= 64);

/// The `wParam` and `lParam` of [`crate::switcher::WM_APP_LAUNCHER`] for `cmd`, caused by the key at `tick`.
pub(super) fn encode(cmd: Cmd, tick: u32) -> (usize, isize) {
    let (seq, code) = match cmd {
        Cmd::Open {
            seq,
            trigger: Trigger::WinKey,
        } => (seq, CODE_OPEN_WIN),
        Cmd::Open {
            seq,
            trigger: Trigger::CtrlEsc,
        } => (seq, CODE_OPEN_ESC),
        Cmd::Close { seq } => (seq, CODE_CLOSE),
    };
    (seq as usize | (code as usize) << 32, tick as isize)
}

/// The command and the tick a [`crate::switcher::WM_APP_LAUNCHER`] message carries. A code this build does not know
/// decodes to a `Close` of that number: never an open.
pub(super) fn decode(wparam: usize, lparam: isize) -> (Cmd, u32) {
    let (seq, code) = (wparam as u32, (wparam as u64 >> 32) as u32);
    let cmd = match code {
        CODE_OPEN_WIN => Cmd::Open {
            seq,
            trigger: Trigger::WinKey,
        },
        CODE_OPEN_ESC => Cmd::Open {
            seq,
            trigger: Trigger::CtrlEsc,
        },
        _ => Cmd::Close { seq },
    };
    (cmd, lparam as u32)
}

/// Set in the `wParam` of a `FLUSH` that comes from a panel which took the foreground.
const FLUSH_TO_PANEL: usize = 1 << 32;

/// The `wParam` of a `FLUSH` of open number `seq`: the number, and whether the panel really has the foreground.
pub(super) fn encode_flush(seq: u32, to_panel: bool) -> usize {
    seq as usize | if to_panel { FLUSH_TO_PANEL } else { 0 }
}

/// The open number and the foreground bit of a `FLUSH`'s `wParam`.
pub(super) fn decode_flush(wparam: usize) -> (u32, bool) {
    (wparam as u32, wparam & FLUSH_TO_PANEL != 0)
}

#[cfg(test)]
mod tests;
