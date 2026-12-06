use super::*;

/// Writes a frame the way `SharedRing::write` does against the table.
fn write(t: &mut SlotTable, seq: u64) -> Option<usize> {
    let g = t.acquire(u64::MAX)?;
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
    let g = t.acquire(u64::MAX).unwrap();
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
fn the_reader_keeps_a_slot_until_it_releases_it_and_the_writer_then_needs_fence_b_at_its_value() {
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
    // Released after a submit that signals fence B at 7; the other slots are free (read_done 0) or pending.
    t.release(held.slot, 7);
    t.take();
    // Fence B is at 6: the released slot is not usable yet. The two free ones are used (the reader takes each frame),
    // then the next frame is dropped.
    let mut granted = Vec::new();
    while let Some(g) = t.acquire(6) {
        granted.push(g.slot);
        t.publish(g.slot, 0, 0, 0);
        t.take();
    }
    assert_eq!(granted.len(), SLOTS - 2, "{granted:?}");
    assert!(!granted.contains(&held.slot));
    // Fence B reaches 7: the slot is the only one free, and it owes nothing afterwards.
    let g = t.acquire(7).expect("the read of the slot is done");
    assert_eq!(g.slot, held.slot);
    assert_eq!(t.slots[held.slot].read_done, 0);
}

#[test]
fn a_free_slot_whose_read_has_not_completed_is_skipped_and_one_that_has_is_preferred() {
    let mut t = SlotTable::new();
    // Slots 0 and 1 were read (fence B values 5 and 3); 2 and 3 never.
    t.release(0, 5);
    t.release(1, 3);
    assert_eq!(t.acquire(4).unwrap().slot, 1, "3 <= 4, 5 > 4: slot 0 waits");
    t.abandon(1);
    t.release(1, 3);
    assert_eq!(t.acquire(2).unwrap().slot, 2, "only the never-read ones");
    t.abandon(2);
    assert_eq!(t.acquire(5).unwrap().slot, 0, "both reads are done");
}

#[test]
fn a_frame_finds_no_slot_while_every_free_slot_is_still_being_read_by_the_gpu() {
    let mut t = SlotTable::new();
    for slot in 0..SLOTS {
        t.release(slot, 10 + slot as u64);
    }
    assert!(t.acquire(9).is_none(), "no pending frame, no read done");
    // Once one read is done a frame is published; the next one replaces it (it was never read) and is not dropped.
    let g = t.acquire(10).unwrap();
    assert!(!g.replaced);
    t.publish(g.slot, 1, 0, 1);
    let next = t.acquire(10).unwrap();
    assert!(next.replaced);
    assert_eq!(
        next.slot, g.slot,
        "the unread frame's slot is the one given up"
    );
}

#[test]
fn a_dropped_frame_waits_for_the_lowest_fence_value_of_the_free_slots() {
    let mut t = SlotTable::new();
    for slot in 0..SLOTS {
        t.release(slot, 20 - slot as u64);
    }
    assert!(t.acquire(10).is_none());
    assert_eq!(t.next_free_at(), Some(17), "slot 3 is read first");
    // The glass holds the slot that frees first: the next one counts.
    t.slots[3].phase = Phase::Held;
    assert_eq!(t.next_free_at(), Some(18));
    // Nothing is free: only the glass's release helps, no fence value does.
    for held in &mut t.slots {
        held.phase = Phase::Held;
    }
    assert_eq!(t.next_free_at(), None);
}

#[test]
fn a_read_that_was_never_submitted_frees_its_slot_when_a_later_read_completes() {
    let mut t = SlotTable::new();
    // Frame A got fence value 1 but its submit never ran; frame B got value 2 and ran.
    t.release(0, 1);
    t.release(1, 2);
    for held in &mut t.slots[2..] {
        held.phase = Phase::Held;
    }
    assert!(t.acquire(0).is_none());
    // Fence B reaches 2: values only grow, so 1 is reached too.
    assert_eq!(t.acquire(2).unwrap().slot, 0);
}

#[test]
fn with_every_slot_held_the_frame_is_dropped() {
    let mut t = SlotTable::new();
    for seq in 1..=SLOTS as u64 {
        write(&mut t, seq).unwrap();
        t.take().unwrap();
    }
    assert!(t.acquire(u64::MAX).is_none());
    t.release(0, 0);
    assert!(t.acquire(u64::MAX).is_some());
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
    let g = t.acquire(u64::MAX).unwrap();
    t.abandon(g.slot);
    assert_eq!(t.acquire(u64::MAX).unwrap().slot, g.slot);
}
