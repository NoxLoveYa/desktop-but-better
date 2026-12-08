//! What the hook does with the Win machine's `ahead` verdict (`docs/start-launcher.md` 2.2, "Flush and drop"): hold an
//! event in the type-ahead buffer, replay the held events as one tagged `SendInput` batch, or drop them. Pure: the
//! batch is built here, `SendInput` is called by the caller after it let go of every borrow.

use dbb_launcher::typeahead::{Buffer, CAP};
use dbb_launcher::winkey::{Ahead, KeyIn, REPLAY_TAG};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, VIRTUAL_KEY,
};

/// `LLKHF_EXTENDED` of `KBDLLHOOKSTRUCT::flags`.
const LLKHF_EXTENDED: u32 = 0x01;

/// The `INPUT` that replays `k`: its key, scan code and extended flag, tagged [`REPLAY_TAG`] so both machines skip it
/// (a buffered Tab never starts an Alt+Tab session).
pub(super) fn replay_input(k: &KeyIn) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if k.up {
        flags |= KEYEVENTF_KEYUP;
    }
    if k.flags & LLKHF_EXTENDED != 0 {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(k.vk as u16),
                wScan: k.scan as u16,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: REPLAY_TAG,
            },
        },
    }
}

/// Up to [`CAP`] replay inputs in arrival order, in fixed storage (the procedure never allocates).
#[derive(Clone, Copy)]
pub(super) struct Batch {
    inputs: [INPUT; CAP],
    len: usize,
}

impl Batch {
    pub(super) fn of(keys: &[KeyIn]) -> Self {
        let blank = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT::default(),
            },
        };
        let mut batch = Self {
            inputs: [blank; CAP],
            len: 0,
        };
        for (slot, k) in batch.inputs.iter_mut().zip(keys) {
            *slot = replay_input(k);
            batch.len += 1;
        }
        batch
    }

    pub(super) fn inputs(&self) -> &[INPUT] {
        &self.inputs[..self.len]
    }
}

/// What the caller does after the machine's `ahead`.
#[derive(Clone, Copy, Default)]
pub(super) struct Held {
    /// `SendInput` these (never an empty batch).
    pub replay: Option<Batch>,
    /// This many events were discarded: count and log them (off the procedure).
    pub lost: usize,
}

/// Carries out `ahead` on `buffer`. `event`: the event the verdict swallowed (`None` for a pass, and for a timer or
/// `FLUSH` with no event). On `Hold` it is appended; on `Flush` it is appended first and so replayed last (it filled the
/// buffer or ran the wait out). An event a full buffer cannot take (the machine's count and the buffer disagree) is
/// counted as lost.
pub(super) fn apply(buffer: &mut Buffer, ahead: Ahead, event: Option<KeyIn>) -> Held {
    let mut held = Held::default();
    let refused = |buffer: &mut Buffer| event.is_some_and(|k| !buffer.push(k));
    match ahead {
        Ahead::Keep => {}
        Ahead::Hold => held.lost = usize::from(refused(buffer)),
        Ahead::Flush => {
            held.lost = usize::from(refused(buffer));
            held.replay = Some(Batch::of(buffer.take())).filter(|b| !b.inputs().is_empty());
        }
        Ahead::Drop => held.lost = buffer.clear(),
    }
    held
}

#[cfg(test)]
mod tests;
