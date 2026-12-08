//! Where and how the hook masks a Win tap so Windows' own Start stays shut (`docs/start-launcher.md` 2.1, "Strategies"):
//! the strategy chosen by `DBB_WIN_MASK`, and the pure plan and `INPUT` lists for it. No Windows call but the reading of
//! the environment (once, when the hook thread starts), so the plan is tested without a hook.

use std::sync::OnceLock;

use dbb_launcher::winkey::{Tap, Verdict};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, VIRTUAL_KEY,
};

use crate::switcher::keys::MASK_VK;
use crate::switcher::rules::MASK_TAG;

/// The environment variable that picks the strategy.
pub(super) const ENV: &str = "DBB_WIN_MASK";
/// The other unassigned key (`VK 0xFF`), for the `vkff` strategy.
const VK_FF: u16 = 0xFF;
/// `LLKHF_EXTENDED` of `KBDLLHOOKSTRUCT::flags`.
const LLKHF_EXTENDED: u32 = 0x01;

/// When the mask key goes in, and which one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Strategy {
    /// `0xE8` right after the Win down.
    Down,
    /// Nothing at the down; at a Win up the real up is swallowed and `0xE8` down, `0xE8` up, a Win up of our own go in
    /// one `SendInput` (the mask is the last thing Windows sees before the release).
    Up,
    /// `Down`, and `Up` as well.
    Both,
    /// Like `Down`, with `VK 0xFF`.
    VkFf,
}

impl Strategy {
    pub(super) const DEFAULT: Self = Self::Up;

    /// The strategy a `DBB_WIN_MASK` value names (case and surrounding spaces ignored).
    pub(super) fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "down" => Some(Self::Down),
            "up" => Some(Self::Up),
            "both" => Some(Self::Both),
            "vkff" => Some(Self::VkFf),
            _ => None,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Down => "down",
            Self::Up => "up",
            Self::Both => "both",
            Self::VkFf => "vkff",
        }
    }

    /// The key the mask is made of.
    pub(super) fn mask_vk(self) -> u16 {
        match self {
            Self::VkFf => VK_FF,
            _ => MASK_VK,
        }
    }

    fn on_down(self) -> bool {
        !matches!(self, Self::Up)
    }

    fn on_up(self) -> bool {
        matches!(self, Self::Up | Self::Both)
    }
}

static STRATEGY: OnceLock<Strategy> = OnceLock::new();

/// The strategy of this process: `DBB_WIN_MASK`, read once, else [`Strategy::DEFAULT`]. Called when the hook thread
/// starts (it logs what it found), never first from the procedure.
pub(super) fn strategy() -> Strategy {
    *STRATEGY.get_or_init(|| {
        let value = std::env::var(ENV).ok();
        let parsed = value.as_deref().and_then(Strategy::parse);
        if let (Some(v), None) = (&value, parsed) {
            log::warn!(
                "launcher: {ENV}={v:?} is not down, up, both or vkff: using {}",
                Strategy::DEFAULT.name()
            );
        }
        let s = parsed.unwrap_or(Strategy::DEFAULT);
        log::info!("launcher: Win mask strategy {} ({ENV})", s.name());
        s
    })
}

/// The mask key to send right after this event: `None` for none. A Win down that starts a hold (`Tap::Down`, Ctrl+Win
/// and Shift+Win too) waits for its up under `up`; a masked verdict that starts none is masked at once under every
/// strategy.
pub(super) fn down_mask(s: Strategy, v: Verdict) -> Option<u16> {
    let waits = v.tap == Tap::Down && !s.on_down();
    (v.mask && !waits).then(|| s.mask_vk())
}

/// The real Win up is replaced by [`up_inputs`] (the up of a hold, under a strategy that masks at the up).
pub(super) fn replaces_up(s: Strategy, v: Verdict) -> bool {
    v.tap == Tap::Up && s.on_up()
}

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
pub(super) fn mask_inputs(mask_vk: u16) -> [INPUT; 2] {
    [
        key(mask_vk, 0, KEYBD_EVENT_FLAGS(0)),
        key(mask_vk, 0, KEYEVENTF_KEYUP),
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
pub(super) fn up_inputs(mask_vk: u16, win: WinKey) -> [INPUT; 3] {
    let [down, up] = mask_inputs(mask_vk);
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

/// The batch that replaces the real up of `win`.
pub(super) fn up_batch(s: Strategy, win: WinKey) -> [INPUT; 3] {
    up_inputs(s.mask_vk(), win)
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

/// What [`send_win_mask`] did for one Win event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Sent {
    /// The real up was replaced and must be swallowed.
    pub swallow: bool,
    /// The new value of "a mask key was sent for this press".
    pub press_masked: bool,
}

/// What the strategy wants sent for this Win event: the mask key after a Win down, or, for the up of a hold, the
/// replacement of the real up. `press_masked`: the value now. `may_replace` is asked only at an up that would be
/// replaced (the launcher must still be active, and no fullscreen app in front unless `launcher.in_fullscreen`): when it
/// says no, the real up passes. `send` takes a batch and returns how many events the system took (it makes any lone down
/// whole itself, [`send_balanced`]).
pub(super) fn send_win_mask(
    s: Strategy,
    key: WinKey,
    v: Verdict,
    press_masked: bool,
    may_replace: impl FnOnce() -> bool,
    mut send: impl FnMut(&[INPUT]) -> u32,
) -> Sent {
    let mut masked = press_masked && v.tap != Tap::Down;
    if let Some(mask_vk) = down_mask(s, v) {
        let batch = mask_inputs(mask_vk);
        if v.tap == Tap::Down {
            masked = send(&batch) as usize == batch.len();
        } else {
            send(&batch);
        }
        return Sent {
            swallow: false,
            press_masked: masked,
        };
    }
    if !replaces_up(s, v) || !may_replace() {
        return Sent {
            swallow: false,
            press_masked: masked,
        };
    }
    let replaced = replace_up(&up_batch(s, key), send);
    Sent {
        swallow: replaced,
        press_masked: masked || replaced,
    }
}
/// The one log line of a launcher open from the Win key (written by the UI thread). `press_masked`: a mask was sent for
/// this press; `masks` and `failures` are the hook's totals.
pub(super) fn report(
    seq: u32,
    s: Strategy,
    press_masked: bool,
    masks: u32,
    failures: u32,
) -> String {
    format!(
        "launcher: Win open {seq}: mask strategy {}, this press masked {}, mask keys sent {masks} ({failures} failed)",
        s.name(),
        if press_masked { "yes" } else { "no" },
    )
}

#[cfg(test)]
mod tests;
