//! The type-ahead buffer (§2.2): keys typed while the panel opens, held and replayed in order; no allocation.
//!
//! The hook thread owns one [`Buffer`]. The Win machine ([`crate::winkey::Machine`]) decides what is held: when a verdict
//! says `Hold` (or `Flush` with `swallow`), the caller `push`es that event; on `Flush` it replays `take()` with one
//! `SendInput` tagged `REPLAY_TAG`; on `Drop` it calls `clear()` and counts the lost keys.

use crate::winkey::KeyIn;

/// Most events the buffer holds (§2.6: one `SendInput` of 32 events at most).
pub const CAP: usize = 32;

const EMPTY: KeyIn = KeyIn {
    vk: 0,
    scan: 0,
    flags: 0,
    up: false,
    repeat: false,
    own: false,
    alt: false,
    ctrl: false,
    shift: false,
    wins_down: 0,
    time: 0,
};

/// A 256-bit set of virtual-key codes: the keys whose down is held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct KeySet([u64; 4]);

impl KeySet {
    pub(crate) const fn new() -> Self {
        Self([0; 4])
    }

    pub(crate) fn insert(&mut self, vk: u32) {
        self.0[(vk as usize >> 6) & 3] |= 1 << (vk & 63);
    }

    pub(crate) fn remove(&mut self, vk: u32) {
        self.0[(vk as usize >> 6) & 3] &= !(1 << (vk & 63));
    }

    pub(crate) fn contains(&self, vk: u32) -> bool {
        self.0[(vk as usize >> 6) & 3] & (1 << (vk & 63)) != 0
    }

    pub(crate) fn clear(&mut self) {
        self.0 = [0; 4];
    }
}

/// Up to [`CAP`] held key events and the set of keys whose down is held. Fixed storage, never allocates.
#[derive(Clone, Copy, Debug)]
pub struct Buffer {
    keys: [KeyIn; CAP],
    len: usize,
    held: KeySet,
}

impl Buffer {
    pub const fn new() -> Self {
        Self {
            keys: [EMPTY; CAP],
            len: 0,
            held: KeySet::new(),
        }
    }

    /// Appends an event. A down marks its key held and an up unmarks it. `false` when the buffer is full (the event is
    /// not stored).
    pub fn push(&mut self, k: KeyIn) -> bool {
        if self.len == CAP {
            return false;
        }
        if k.up {
            self.held.remove(k.vk);
        } else {
            self.held.insert(k.vk);
        }
        self.keys[self.len] = k;
        self.len += 1;
        true
    }

    /// The held events in arrival order, and the buffer is empty afterwards (the slice stays valid until the next
    /// `push`).
    pub fn take(&mut self) -> &[KeyIn] {
        let n = self.len;
        self.len = 0;
        self.held.clear();
        &self.keys[..n]
    }

    /// True when the down of `vk` is held (its up has not come).
    pub fn held(&self, vk: u32) -> bool {
        self.held.contains(vk)
    }

    /// Empties the buffer and returns how many events it held (the caller logs them as lost).
    pub fn clear(&mut self) -> usize {
        let n = self.len;
        self.len = 0;
        self.held.clear();
        n
    }
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
