//! How the hook masks a Win tap so Windows' own Start stays shut (`docs/start-launcher.md` 2.1): the real up of a clean
//! tap is swallowed and replaced by the mask key and a Win up of our own, in one `SendInput`. The pure plan and the
//! `INPUT` lists, with no Windows call, so the plan is tested without a hook.

use dbb_launcher::winkey::{Tap, Verdict};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, VIRTUAL_KEY,
};

use crate::switcher::keys::MASK_VK;
use crate::switcher::rules::MASK_TAG;

/// `LLKHF_EXTENDED` of `KBDLLHOOKSTRUCT::flags`.
const LLKHF_EXTENDED: u32 = 0x01;

fn key(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: MASK_TAG,
            },
        },
    }
}

/// The mask key, down and up, tagged [`MASK_TAG`].
pub(super) fn mask_inputs() -> [INPUT; 2] {
    [
        key(MASK_VK, 0, KEYBD_EVENT_FLAGS(0)),
        key(MASK_VK, 0, KEYEVENTF_KEYUP),
    ]
}

/// A real Win key event, as the hook procedure read it: `vk`, `scan` and `flags` of `KBDLLHOOKSTRUCT`.
#[derive(Clone, Copy, Debug)]
pub(super) struct WinKey {
    pub vk: u32,
    pub scan: u32,
    pub flags: u32,
}

/// What replaces a real Win up: the mask key down and up, then the up of `win` (same `vk`, same scan code, the extended
/// flag of the real event; `KEYEVENTF_SCANCODE` stays off, so the key is still named by `vk`). All three carry
/// [`MASK_TAG`], so the hook's machines skip every one: the injected up is never taken for a Win event again, and cannot
/// be swallowed by this hook.
pub(super) fn up_inputs(win: WinKey) -> [INPUT; 3] {
    let [down, up] = mask_inputs();
    let ext = if win.flags & LLKHF_EXTENDED != 0 {
        KEYEVENTF_EXTENDEDKEY
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    [
        down,
        up,
        key(win.vk as u16, win.scan as u16, KEYEVENTF_KEYUP | ext),
    ]
}

/// The tagged up that closes a batch of which the system took exactly one event, a key down (a mask key down left
/// alone, or a Win key never to be released by it): without it that key would stay down.
pub(super) fn lone_up(batch: &[INPUT], taken: u32) -> Option<INPUT> {
    let first = batch.first().filter(|_| taken == 1)?;
    // SAFETY: only keyboard inputs are built here.
    let mut ki = unsafe { first.Anonymous.ki };
    if ki.dwFlags.0 & KEYEVENTF_KEYUP.0 != 0 {
        return None;
    }
    ki.dwFlags |= KEYEVENTF_KEYUP;
    ki.dwExtraInfo = MASK_TAG;
    Some(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    })
}

/// Sends `batch` with `send` (`SendInput`: it returns how many events the system took), and when it took only the first
/// event and that was a key down, one more call sends that key's up ([`lone_up`]). Returns what the first call took.
pub(super) fn send_balanced(batch: &[INPUT], mut send: impl FnMut(&[INPUT]) -> u32) -> u32 {
    let taken = send(batch);
    if let Some(up) = lone_up(batch, taken) {
        send(&[up]);
    }
    taken
}

/// Sends `batch` with `send` and says whether the real up may be swallowed: only when every event, the injected Win up
/// last, was taken. A partial or refused send swallows nothing: the real up passes, so no Win key is left down.
pub(super) fn replace_up(batch: &[INPUT], send: impl FnOnce(&[INPUT]) -> u32) -> bool {
    send(batch) as usize == batch.len()
}

/// What the hook sends for this Win event. A masked verdict that starts no hold (a Win that is already part of a
/// shortcut) gets the mask key at once; a Win down that starts a hold (`Tap::Down`, Ctrl+Win and Shift+Win too) waits
/// for its up, where the real up is replaced by [`up_inputs`]. `may_replace` is asked only at an up that would be
/// replaced (the launcher must still be active, and no fullscreen app in front unless `launcher.in_fullscreen`): when it
/// says no, the real up passes. `send` takes a batch and returns how many events the system took (it makes any lone
/// down whole itself, [`send_balanced`]). `true`: the real up was replaced and the caller swallows it.
pub(super) fn send_win_mask(
    key: WinKey,
    v: Verdict,
    may_replace: impl FnOnce() -> bool,
    mut send: impl FnMut(&[INPUT]) -> u32,
) -> bool {
    if v.mask && v.tap != Tap::Down {
        send(&mask_inputs());
        return false;
    }
    v.tap == Tap::Up && may_replace() && replace_up(&up_inputs(key), send)
}

#[cfg(test)]
mod tests;
