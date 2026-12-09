//! Win+Space opens the launcher and nothing else (`docs/start-launcher.md` 2.2, decision D2).
//!
//! A plain Space down in a clean hold is swallowed, so Windows sees a bare Win tap (no layout switch, no flyout), and
//! the hold ends like a Win tap: the real Win up is replaced and the panel opens or closes. The Space repeats and its up
//! are swallowed too, whenever they come (also after the Win up); a swallowed down never leaves its up to pass alone.

use super::{Facts, KeyIn, Machine, Verdict};

pub(super) const VK_SPACE: u32 = 0x20;

impl Machine {
    /// An event of the Space whose down was swallowed for Win+Space: its repeats and its up are swallowed, in any state.
    /// A fresh press (not a repeat, so the up was lost) is no part of it: the flag goes and the event is handled as usual.
    pub(super) fn swallowed_space(&mut self, k: &KeyIn) -> Option<Verdict> {
        if !self.space || k.vk != VK_SPACE {
            return None;
        }
        if !k.up && !k.repeat {
            self.space = false;
            return None;
        }
        self.space &= !k.up;
        Some(Verdict {
            swallow: true,
            ..Verdict::PASS
        })
    }

    /// Whether the Space down `k` in a hold is Win+Space and not a shortcut: the hold is clean, no other key went
    /// down in it, and no Ctrl, Shift or Alt is down. A hold that is not clean (Win+Ctrl+Space, Win+Shift+Space,
    /// Win+Alt+Space, a click, a long hold) or has a chord (Win+E, then Space) leaves the Space to Windows.
    pub(super) fn takes_space(&self, k: &KeyIn, f: Facts, clean: bool, chord: bool) -> bool {
        k.vk == VK_SPACE
            && !k.up
            && !k.repeat
            && clean
            && !chord
            && f.active
            && self.stale.is_none()
            && !(k.ctrl || k.shift || k.alt)
    }

    /// The machine swallows Space events after a Win+Space down until the Space up (or a fresh press) comes.
    /// The hook thread keeps its machine running while this is true, whatever the launcher's `active` says.
    pub const fn swallows_space(&self) -> bool {
        self.space
    }

    /// Carries the Space that is still being swallowed over to a machine that starts over (a give-back).
    pub const fn keeping_space(mut self, space: bool) -> Self {
        self.space = space;
        self
    }
}
