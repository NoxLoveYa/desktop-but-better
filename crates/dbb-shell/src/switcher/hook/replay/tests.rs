use super::*;
use dbb_launcher::winkey::Ahead;

fn key(vk: u32, up: bool) -> KeyIn {
    KeyIn {
        vk,
        scan: vk + 0x100,
        flags: 0,
        up,
        repeat: false,
        own: false,
        alt: false,
        ctrl: false,
        shift: false,
        wins_down: 0,
        time: 0,
    }
}

fn vks(held: &Held) -> Vec<(u16, bool)> {
    let batch = held.replay.as_ref().expect("a replay");
    batch
        .inputs()
        .iter()
        // SAFETY: every input of a batch is a keyboard input.
        .map(|i| unsafe { (i.Anonymous.ki.wVk.0, i.Anonymous.ki.dwFlags.0 & 2 != 0) })
        .collect()
}

#[test]
fn a_replayed_key_carries_its_scan_code_its_flags_and_the_replay_tag() {
    let mut k = key(0x41, false);
    k.flags = 0x01; // LLKHF_EXTENDED
    let i = replay_input(&k);
    assert_eq!(i.r#type, INPUT_KEYBOARD);
    // SAFETY: a keyboard input.
    let ki = unsafe { i.Anonymous.ki };
    assert_eq!((ki.wVk.0, ki.wScan), (0x41, 0x141));
    assert_eq!(ki.dwExtraInfo, REPLAY_TAG);
    assert_eq!(ki.dwFlags, KEYEVENTF_EXTENDEDKEY);
    let up = replay_input(&key(0x41, true));
    // SAFETY: a keyboard input.
    assert_eq!(unsafe { up.Anonymous.ki.dwFlags }, KEYEVENTF_KEYUP);
}

#[test]
fn the_fake_ctrl_of_altgr_keeps_its_scan_code() {
    let mut k = key(0xA2, false);
    k.scan = 0x21D;
    // SAFETY: a keyboard input.
    assert_eq!(unsafe { replay_input(&k).Anonymous.ki.wScan }, 0x21D);
}

#[test]
fn hold_appends_and_keep_does_nothing() {
    let mut b = Buffer::new();
    let held = apply(&mut b, Ahead::Hold, Some(key(0x41, false)));
    assert!(held.replay.is_none() && held.lost == 0);
    assert!(b.held(0x41));
    let held = apply(&mut b, Ahead::Keep, Some(key(0x42, false)));
    assert!(held.replay.is_none() && held.lost == 0);
    assert!(!b.held(0x42), "a pass is never held");
}

#[test]
fn flush_replays_the_buffer_in_order_and_a_swallowed_event_comes_last() {
    let mut b = Buffer::new();
    apply(&mut b, Ahead::Hold, Some(key(0x41, false)));
    apply(&mut b, Ahead::Hold, Some(key(0x41, true)));
    let held = apply(&mut b, Ahead::Flush, Some(key(0x42, false)));
    assert_eq!(vks(&held), [(0x41, false), (0x41, true), (0x42, false)]);
    assert_eq!(held.lost, 0);
    assert_eq!(b.clear(), 0, "the buffer is empty after the replay");
}

#[test]
fn a_flush_without_an_event_replays_what_is_held_and_nothing_held_sends_nothing() {
    let mut b = Buffer::new();
    assert!(apply(&mut b, Ahead::Flush, None).replay.is_none());
    apply(&mut b, Ahead::Hold, Some(key(0x41, false)));
    let held = apply(&mut b, Ahead::Flush, None);
    assert_eq!(vks(&held), [(0x41, false)]);
}

#[test]
fn drop_empties_the_buffer_and_counts_the_lost_keys() {
    let mut b = Buffer::new();
    for vk in [0x41, 0x42, 0x43] {
        apply(&mut b, Ahead::Hold, Some(key(vk, false)));
    }
    let held = apply(&mut b, Ahead::Drop, Some(key(0x11, false)));
    assert!(held.replay.is_none());
    assert_eq!(held.lost, 3);
    assert_eq!(apply(&mut b, Ahead::Drop, None).lost, 0);
    assert!(!b.held(0x41));
}

#[test]
fn a_full_buffer_replays_all_thirty_two_and_counts_the_event_it_could_not_take() {
    let mut b = Buffer::new();
    for _ in 0..CAP {
        apply(&mut b, Ahead::Hold, Some(key(0x41, false)));
    }
    let held = apply(&mut b, Ahead::Flush, Some(key(0x42, false)));
    assert_eq!(held.replay.as_ref().map(|r| r.inputs().len()), Some(CAP));
    assert_eq!(held.lost, 1);
    let held = apply(&mut b, Ahead::Hold, Some(key(0x41, false)));
    assert_eq!(held.lost, 0, "the flush emptied it");
}
