//! The unassigned key the switcher's UI sends over a fullscreen app so Windows lets the switch through
//! (`docs/window-switching.md` 3.3, "Mask key" and "Games and anti-cheat"; owner decision 2026-12-06). Opt-in through
//! `switcher.in_fullscreen`, off by default: the game's anti-cheat sees the injected key (`VK 0xE8`, never Alt).
//!
//! Two places send it, both on the UI thread, at most [`MAX_KEYS`] pairs per session between them:
//!
//! 1. at `Open`, when the overlay could not take the foreground and a fullscreen app of another process is in front: one
//!    pair, then the popup host asks for the foreground once more (`popup::Content::retry_foreground`);
//! 2. at the commit, when the overlay still does not hold the foreground and the plain raise is refused over that app:
//!    one pair, then the plain call again, before the attach, the retry and the z-order raise
//!    (`glass_window::raise::rungs`).
//!
//! The hook thread also sends its mask key at the first Tab over a fullscreen app when the setting is on; that one is
//! counted apart ([`Report::hook`]): three pairs per Alt+Tab at most. The dock click and the window list send their own
//! one pair (`apps::focus::dock_key`); the menus send nothing.

use crate::apps::focus::MaskKey;
use crate::glass_window::foreground_other_fullscreen;

/// Pairs the UI may send in one session (the open and the commit).
pub const MAX_KEYS: u8 = 2;

/// Pairs left for a session that sent `sent` already; none when the setting is off.
pub fn keys_left(allowed: bool, sent: u8) -> u8 {
    if allowed {
        MAX_KEYS.saturating_sub(sent)
    } else {
        0
    }
}

/// The key the commit's raise may send; `None` when no pair is left.
pub fn mask_key(left: u8) -> Option<MaskKey> {
    (left > 0).then_some(MaskKey {
        left,
        send: super::send_mask_key,
    })
}

/// `switcher.in_fullscreen` is on.
pub fn allowed() -> bool {
    super::keys_in_fullscreen()
}

/// The open's key: one pair when one is left and a fullscreen app of another process is in front. `true`: it was sent.
pub fn send_at_open(left: u8) -> bool {
    left > 0 && foreground_other_fullscreen() && super::send_mask_key()
}

/// What a session sent over a fullscreen app, for its log line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// The hook sent its mask key at the first Tab.
    pub hook: u8,
    /// The UI's pairs (open and commit).
    pub ui: u8,
    /// Whether the foreground was taken right after the last key of the UI (`None`: no key, or no answer).
    pub after: Option<bool>,
}

impl Report {
    /// The part of the session's line; `None` when nothing was sent (the line then stays as it was).
    pub fn line(&self) -> Option<String> {
        let total = self.hook + self.ui;
        if total == 0 {
            return None;
        }
        let after = match self.after {
            Some(true) => "taken",
            Some(false) => "refused",
            None => "-",
        };
        Some(format!(
            "mask keys over a fullscreen app: {total} (hook {}, ui {}), fg after mask: {after}",
            self.hook, self.ui
        ))
    }
}

#[cfg(test)]
mod tests;
