use super::*;

#[test]
fn the_tags_are_four_distinct_ascii_values() {
    assert_eq!(MASK_TAG, 0x4442_4D4B);
    assert_eq!(LADDER_TAG, 0x4442_4C44);
    assert_eq!(REPLAY_TAG, 0x4442_5250);
    assert_eq!(SYNTH_TAG, 0x4442_5359);
    let tags = [MASK_TAG, LADDER_TAG, REPLAY_TAG, SYNTH_TAG];
    for (i, a) in tags.iter().enumerate() {
        assert!(tags[i + 1..].iter().all(|b| a != b));
    }
}

#[test]
fn machine_and_buffer_are_plain_const_data() {
    const M: Machine = Machine::new();
    const BUF: Buffer = Buffer::new();
    assert!(!M.is_opening());
    let mut copy = BUF;
    assert_eq!(copy.clear(), 0);
    assert!(size_of::<Machine>() < 128);
}

#[test]
fn machine_and_buffer_are_copy() {
    fn is_copy<T: Copy>() {}
    is_copy::<Machine>();
    is_copy::<Buffer>();
}

#[test]
fn own_events_pass_untouched_in_every_state() {
    let own = |k: KeyIn| KeyIn { own: true, ..k };
    let mut m = Machine::new();
    assert_eq!(m.key(own(dn(VK_LWIN, 0)), IDLE), Verdict::PASS);
    assert_eq!(m.key(own(ctrl_esc(0)), IDLE), Verdict::PASS);
    // WinHeld: an own event does not spoil the hold.
    m.key(dn(VK_LWIN, 10), IDLE);
    assert_eq!(m.key(own(dn(0xE8, 11)), IDLE), Verdict::PASS);
    assert_eq!(m.key(own(up(0xE8, 11)), IDLE), Verdict::PASS);
    assert_eq!(
        m.key(up(VK_LWIN, 60), IDLE).post,
        open_cmd(1, Trigger::WinKey)
    );
    m.posted(true);
    // Opening: an own (replayed) key is neither held nor dropped.
    assert_eq!(m.key(own(dn(A, 70)), IDLE), Verdict::PASS);
    assert!(m.is_opening());
    // EscHeld.
    let mut m = Machine::new();
    assert!(m.key(ctrl_esc(0), IDLE).swallow);
    assert_eq!(m.key(own(up(VK_ESCAPE, 5)), IDLE), Verdict::PASS);
    assert!(m.key(up(VK_ESCAPE, 6), IDLE).swallow);
}
