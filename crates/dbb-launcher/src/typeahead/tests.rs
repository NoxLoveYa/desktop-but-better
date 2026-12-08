use super::*;

fn key(vk: u32, up: bool, time: u32) -> KeyIn {
    KeyIn {
        vk,
        scan: vk + 1,
        flags: 0x10,
        up,
        repeat: false,
        own: false,
        alt: false,
        ctrl: false,
        shift: false,
        wins_down: 0,
        time,
    }
}

#[test]
fn a_new_buffer_is_empty() {
    let mut b = Buffer::new();
    assert!(b.take().is_empty());
    assert!(!b.held(0x41));
    assert_eq!(b.clear(), 0);
}

#[test]
fn push_keeps_order_and_take_empties_the_buffer() {
    let mut b = Buffer::new();
    let keys = [key(0x41, false, 1), key(0x42, false, 2), key(0x41, true, 3)];
    for k in keys {
        assert!(b.push(k));
    }
    assert_eq!(b.take(), keys);
    assert!(b.take().is_empty());
}

#[test]
fn held_follows_downs_and_ups() {
    let mut b = Buffer::new();
    b.push(key(0x41, false, 1));
    b.push(key(0x42, false, 2));
    assert!(b.held(0x41) && b.held(0x42) && !b.held(0x43));
    b.push(key(0x41, true, 3));
    assert!(!b.held(0x41) && b.held(0x42));
    b.take();
    assert!(!b.held(0x42), "take forgets the held keys");
}

#[test]
fn held_covers_every_virtual_key() {
    let mut b = Buffer::new();
    for vk in [0, 63, 64, 127, 128, 191, 192, 255] {
        assert!(!b.held(vk));
        b.push(key(vk, false, 0));
        assert!(b.held(vk), "vk {vk}");
    }
}

#[test]
fn the_33rd_push_is_refused() {
    let mut b = Buffer::new();
    for i in 0..CAP as u32 {
        assert!(b.push(key(0x30 + i % 10, false, i)));
    }
    let late = key(0x41, false, 99);
    assert!(!b.push(late));
    assert!(!b.held(0x41), "a refused event is not recorded");
    let all = b.take();
    assert_eq!(all.len(), CAP);
    assert!(all.iter().all(|k| k.vk != 0x41));
}

#[test]
fn clear_returns_the_dropped_count_and_forgets_held_keys() {
    let mut b = Buffer::new();
    b.push(key(0x41, false, 1));
    b.push(key(0x42, false, 2));
    assert_eq!(b.clear(), 2);
    assert!(!b.held(0x41));
    assert!(b.take().is_empty());
}

#[test]
fn the_events_keep_their_scan_codes_and_flags() {
    let mut b = Buffer::new();
    b.push(key(0x41, false, 7));
    let k = b.take()[0];
    assert_eq!((k.scan, k.flags, k.time), (0x42, 0x10, 7));
}

#[test]
fn a_buffer_is_reusable_after_a_full_cycle() {
    let mut b = Buffer::new();
    for _ in 0..3 {
        for i in 0..CAP as u32 {
            assert!(b.push(key(0x41, i % 2 == 1, i)));
        }
        assert_eq!(b.take().len(), CAP);
    }
}
