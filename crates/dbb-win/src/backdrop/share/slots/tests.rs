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
