//! The injected keys of the ladder's last step, the tag that marks them for a keyboard hook, and the modifiers that stop them.
//!
//! The keys carry [`LADDER_TAG`] in `dwExtraInfo`. A low-level keyboard hook of this process (the Alt+Tab switcher) must
//! not read them as the user's Alt, and the admin helper's keys pass through that hook too: the hook skips exactly the
//! injected keys that carry the tag (`switcher::rules::is_own_key`), and no others, so another program's injected Alt is
//! still input like any other.

/// `dwExtraInfo` of the ladder's own keys ("DBLD"). Next to the switcher's `MASK_TAG` ("DBMK").
pub const LADDER_TAG: usize = 0x4442_4C44;

/// `VK_MENU`.
pub const VK_ALT: u16 = 0x12;
/// An unassigned virtual key (0xE8): pressed between Alt's down and up so the app in front does not read a lone Alt tap as
/// "open my menu". Unlike Ctrl, no game reads it (Ctrl is crouch in many).
pub const VK_NOOP: u16 = 0xE8;

/// The sequence of the last step, as `(virtual key, key up)`: Alt down, the unassigned key down and up, Alt up. Windows then
/// counts this process as the one that received the last input, and the key between Alt's two events keeps the app in
/// front from opening its menu.
pub const SEQUENCE: [(u16, bool); 4] = [
    (VK_ALT, false),
    (VK_NOOP, false),
    (VK_NOOP, true),
    (VK_ALT, true),
];

/// The sequence when Alt is already held down (the user's finger on it): its own events would change nothing, so only the
/// unassigned key is tapped.
pub const SEQUENCE_ALT_HELD: [(u16, bool); 2] = [(VK_NOOP, false), (VK_NOOP, true)];

/// The sequence to send, for whether Alt is held down.
pub fn sequence(alt_held: bool) -> &'static [(u16, bool)] {
    if alt_held {
        &SEQUENCE_ALT_HELD
    } else {
        &SEQUENCE
    }
}

/// The key-ups that undo what a partial `SendInput` left down, in the reverse order of the presses: the first `sent` events
/// of `seq` went in, so every key with a down among them and no later up in them is still held.
pub fn unreleased(seq: &[(u16, bool)], sent: usize) -> Vec<(u16, bool)> {
    let mut down: Vec<u16> = Vec::new();
    for &(vk, up) in seq.iter().take(sent) {
        if up {
            down.retain(|k| *k != vk);
        } else {
            down.push(vk);
        }
    }
    down.into_iter().rev().map(|vk| (vk, true)).collect()
}

/// Which modifier keys the user holds down (`GetAsyncKeyState`) when the keys of the ladder are about to go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub win: bool,
}

impl Held {
    /// A held Shift, Ctrl or Win would combine with the injected tap into a shortcut (Ctrl+Alt+..., Win+...): no keys then.
    /// A held Alt is not in the way: the Alt events are left out ([`sequence`]).
    pub fn blocks_keys(self) -> bool {
        self.shift || self.ctrl || self.win
    }
}

impl std::fmt::Display for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = [
            (self.shift, "Shift"),
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.win, "Win"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
        f.write_str(&names.join("+"))
    }
}

#[cfg(test)]
mod tests;
