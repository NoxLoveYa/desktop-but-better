//! The bookkeeping of the shared ring: which slot is free, which holds the newest unread frame,
//! which the glass is reading. No GPU objects, so it is unit-tested. One writer (the capture pool
//! thread) and one reader (the UI thread) use it under the ring's mutex.

/// Textures in the ring: one being written, one waiting for the glass, one being read, one spare.
pub const SLOTS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    /// Nobody uses it; the writer may take it once fence B has reached `read_done`.
    Free,
    /// Holds the newest frame, not yet taken by the glass.
    Pending,
    /// The glass has taken it and is (about to be) reading it.
    Held,
}

#[derive(Clone, Copy)]
pub(super) struct SlotState {
    pub phase: Phase,
    /// Fence B value that must be reached before the writer writes here again (0: the slot was never read).
    pub read_done: u64,
}

/// The newest published frame.
pub(super) struct Pending {
    pub slot: usize,
    /// Fence A value that is signalled when the copy into the slot is done.
    pub ready: u64,
    pub time: i64,
    pub seq: u64,
}

pub(super) struct SlotTable {
    pub slots: [SlotState; SLOTS],
    pending: Option<Pending>,
    /// Counts the capture sessions the ring served: [`SlotTable::discard`] starts a new one. A writer holds the epoch it
    /// was made for and its frames are refused once it is not the current one.
    epoch: u64,
}

/// What the writer gets for its next frame.
pub(super) struct Grant {
    pub slot: usize,
    /// An unread frame was given up to make room.
    pub replaced: bool,
}

impl SlotTable {
    pub fn new() -> Self {
        Self {
            slots: [SlotState {
                phase: Phase::Free,
                read_done: 0,
            }; SLOTS],
            pending: None,
            epoch: 0,
        }
    }

    /// The epoch a writer made now belongs to.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Starts a new epoch: the unread frame is dropped (its slot owes no fence, the glass never read it) and a writer of
    /// an older epoch, one that is still running after its session was stopped, can no longer publish.
    pub fn discard(&mut self) {
        if let Some(p) = self.take() {
            self.release(p.slot, 0);
        }
        self.epoch += 1;
    }

    /// The writer of `epoch` may still take slots and publish.
    pub fn is_current(&self, epoch: u64) -> bool {
        self.epoch == epoch
    }

    /// The slot the writer may fill, given the value fence B has reached (`completed`): a free slot whose last read is
    /// done, else the one holding an unread frame (the newer frame replaces it; it was never read, so it owes
    /// nothing). `None` when the glass holds the other slots or its reads of them have not run yet: the frame is
    /// dropped, the writer never waits for the GPU. Fence values only grow, so a slot whose read was never submitted
    /// (a frame dropped between `done_reading` and the submit) is free again as soon as a later read completes.
    pub fn acquire(&mut self, completed: u64) -> Option<Grant> {
        let free = self
            .slots
            .iter()
            .position(|s| s.phase == Phase::Free && s.read_done <= completed);
        let (slot, replaced) = match free {
            Some(free) => (free, false),
            None => (self.pending.take()?.slot, true),
        };
        // The slot stays `Free` while the (only) writer fills it: nothing else looks at a `Free` slot.
        self.slots[slot].read_done = 0;
        Some(Grant { slot, replaced })
    }

    /// After [`acquire`](Self::acquire) found nothing: the value fence B must reach before a free slot can be written, the
    /// lowest `read_done` of the free slots. `None` when no slot is free (the glass holds them: only its release frees one).
    pub fn next_free_at(&self) -> Option<u64> {
        self.slots
            .iter()
            .filter(|s| s.phase == Phase::Free)
            .map(|s| s.read_done)
            .min()
    }

    /// The writer finished `slot`: it is the newest frame now. True when it replaced an unread
    /// one (whose slot is free again; nothing owes it a wait, the glass queue never read it).
    pub fn publish(&mut self, slot: usize, ready: u64, time: i64, seq: u64) -> bool {
        self.slots[slot].phase = Phase::Pending;
        let newer = Pending {
            slot,
            ready,
            time,
            seq,
        };
        match self.pending.replace(newer) {
            Some(old) => {
                self.slots[old.slot] = SlotState {
                    phase: Phase::Free,
                    read_done: 0,
                };
                true
            }
            None => false,
        }
    }

    /// The writer could not finish `slot`: it is free again.
    pub fn abandon(&mut self, slot: usize) {
        self.slots[slot].phase = Phase::Free;
    }

    /// A published frame waits for the reader.
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// The reader takes the newest frame.
    pub fn take(&mut self) -> Option<Pending> {
        let p = self.pending.take()?;
        self.slots[p.slot].phase = Phase::Held;
        Some(p)
    }

    /// The reader is done with `slot`; the writer writes there again only once fence B has reached `read_done`
    /// (0: the slot was never read).
    pub fn release(&mut self, slot: usize, read_done: u64) {
        self.slots[slot] = SlotState {
            phase: Phase::Free,
            read_done,
        };
    }
}

#[cfg(test)]
mod tests;
