//! The bookkeeping of the shared ring: which slot is free, which holds the newest unread frame,
//! which the glass is reading. No GPU objects, so it is unit-tested. One writer (the capture pool
//! thread) and one reader (the UI thread) use it under the ring's mutex.

/// Textures in the ring: one being written, one waiting for the glass, one being read, one spare.
pub const SLOTS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    /// Nobody uses it; the writer may take it after waiting for `read_done` on fence B.
    Free,
    /// Holds the newest frame, not yet taken by the glass.
    Pending,
    /// The glass has taken it and is (about to be) reading it.
    Held,
}

#[derive(Clone, Copy)]
pub(super) struct SlotState {
    pub phase: Phase,
    /// Fence B value the writer must wait for before it writes again (0: nothing to wait for).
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
    /// Fence B value to wait for before writing (0: none).
    pub wait: u64,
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

    /// The slot the writer may fill: a free one, else the one holding an unread frame (the newer
    /// frame replaces it). `None` only when the glass holds every slot.
    pub fn acquire(&mut self) -> Option<Grant> {
        let (slot, replaced) = match self.slots.iter().position(|s| s.phase == Phase::Free) {
            Some(free) => (free, false),
            None => (self.pending.take()?.slot, true),
        };
        // The writer waits for that value itself, so it is not owed any more. The slot stays
        // `Free` while the (only) writer fills it: nothing else looks at a `Free` slot.
        let wait = std::mem::take(&mut self.slots[slot].read_done);
        Some(Grant {
            slot,
            wait,
            replaced,
        })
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

    /// The reader is done with `slot`; the writer must wait for `read_done` on fence B before it
    /// writes there (0: the slot was never read).
    pub fn release(&mut self, slot: usize, read_done: u64) {
        self.slots[slot] = SlotState {
            phase: Phase::Free,
            read_done,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a frame the way `SharedRing::write` does against the table.
    fn write(t: &mut SlotTable, seq: u64) -> Option<usize> {
        let g = t.acquire()?;
        t.publish(g.slot, seq, 0, seq);
        Some(g.slot)
    }

    #[test]
    fn a_fast_writer_with_no_reader_never_runs_out_of_slots() {
        // The leak LB4 found: a frame replaced before the glass took it kept its slot forever, and
        // after four frames the writer dropped everything.
        let mut t = SlotTable::new();
        for seq in 1..=1000 {
            assert!(write(&mut t, seq).is_some(), "frame {seq} found no slot");
        }
        assert_eq!(t.take().map(|p| p.seq), Some(1000), "the newest frame wins");
        assert!(t.take().is_none());
    }

    #[test]
    fn a_publish_over_an_unread_frame_frees_its_slot() {
        let mut t = SlotTable::new();
        let a = write(&mut t, 1).unwrap();
        let g = t.acquire().unwrap();
        assert_ne!(g.slot, a);
        assert!(!g.replaced);
        assert!(
            t.publish(g.slot, 2, 0, 2),
            "the second frame replaced the first"
        );
        let free = t.slots.iter().filter(|s| s.phase == Phase::Free).count();
        assert_eq!(free, SLOTS - 1, "only the newest frame holds a slot");
    }

    #[test]
    fn the_reader_keeps_a_slot_until_it_releases_it_and_the_writer_then_waits() {
        let mut t = SlotTable::new();
        write(&mut t, 1).unwrap();
        let held = t.take().unwrap();
        // The glass holds one slot; the writer can still write SLOTS - 1 frames, then replaces.
        for seq in 2..=50 {
            let slot = write(&mut t, seq).unwrap();
            assert_ne!(
                slot, held.slot,
                "the writer took the slot the glass is reading"
            );
        }
        // Released after a submit that signalled fence B at 7: whoever writes there waits for 7.
        t.release(held.slot, 7);
        t.take();
        let mut waits = Vec::new();
        while let Some(g) = t.acquire() {
            waits.push((g.slot, g.wait));
            t.publish(g.slot, 0, 0, 0);
            t.take();
            if waits.len() == SLOTS {
                break;
            }
        }
        assert!(waits.contains(&(held.slot, 7)), "{waits:?}");
        assert_eq!(
            waits.iter().filter(|w| w.1 == 7).count(),
            1,
            "the wait is owed once"
        );
    }

    #[test]
    fn with_every_slot_held_the_frame_is_dropped() {
        let mut t = SlotTable::new();
        for seq in 1..=SLOTS as u64 {
            write(&mut t, seq).unwrap();
            t.take().unwrap();
        }
        assert!(t.acquire().is_none());
        t.release(0, 0);
        assert!(t.acquire().is_some());
    }

    #[test]
    fn a_new_epoch_drops_the_unread_frame_and_refuses_the_old_writer() {
        let mut t = SlotTable::new();
        let old = t.epoch();
        assert!(t.is_current(old));
        write(&mut t, 1).unwrap();
        t.discard();
        assert!(
            t.take().is_none(),
            "the frame of the old session is not the new session's first frame"
        );
        assert!(
            !t.is_current(old),
            "the old session's handler, still running, may not publish"
        );
        assert!(t.is_current(t.epoch()));
        assert_eq!(
            t.slots.iter().filter(|s| s.phase == Phase::Free).count(),
            SLOTS,
            "its slot is free again"
        );
        // Each session has its own epoch, however often the ring is reused.
        let second = t.epoch();
        t.discard();
        assert!(!t.is_current(second) && !t.is_current(old));
        // A slot the glass holds stays held across the discard.
        write(&mut t, 2).unwrap();
        let held = t.take().unwrap();
        t.discard();
        assert_eq!(t.slots[held.slot].phase, Phase::Held);
    }

    #[test]
    fn an_abandoned_slot_is_free_again() {
        let mut t = SlotTable::new();
        let g = t.acquire().unwrap();
        t.abandon(g.slot);
        assert_eq!(t.acquire().unwrap().slot, g.slot);
    }
}
