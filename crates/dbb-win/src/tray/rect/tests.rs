use super::*;

/// The bytes shell32 sent for `Shell_NotifyIconGetRect({hWnd 0x9b6168c, uID 7})`, op 2 (captured 2026-12-06).
const CAPTURED_OP2: [u8; 40] = [
    0x23, 0x34, 0x75, 0x34, 0x02, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x8C, 0x16, 0xB6, 0x09, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

#[test]
fn the_bytes_shell32_sent_are_read() {
    assert_eq!(
        parse_request(&CAPTURED_OP2),
        Some(Request {
            op: Op::Position,
            hwnd: 0x09b6_168c,
            uid: 7,
            guid: [0; 16],
        })
    );
    let mut op1 = CAPTURED_OP2;
    op1[4] = 1;
    assert_eq!(parse_request(&op1).map(|r| r.op), Some(Op::Size));
    assert_eq!(build_request(2, 0x09b6_168c, 7, [0; 16]), CAPTURED_OP2);
}

#[test]
fn a_guid_call_carries_the_guid() {
    let guid = *b"0123456789abcdef";
    let r = parse_request(&build_request(2, 0, 0, guid)).unwrap();
    assert_eq!((r.hwnd, r.uid, r.guid), (0, 0, guid));
}

#[test]
fn a_buffer_that_is_not_the_known_layout_is_not_read() {
    for len in [0, 8, 39, 41] {
        let mut b = CAPTURED_OP2.to_vec();
        b.resize(len, 0);
        assert_eq!(parse_request(&b), None, "length {len}");
    }
    let mut bad_signature = CAPTURED_OP2;
    bad_signature[0] ^= 1;
    assert_eq!(parse_request(&bad_signature), None);
    let mut bad_size = CAPTURED_OP2;
    bad_size[8] = 0x28;
    assert_eq!(parse_request(&bad_size), None);
    for op in [0, 3, 0xFFFF_FFFF] {
        assert_eq!(
            parse_request(&build_request(op, 1, 1, [0; 16])),
            None,
            "op {op}"
        );
    }
}

/// What shell32 makes of the two replies (read back from the probe): `{left, top, left + width, top + height}`.
fn rect_shell32_makes(pos: isize, size: isize) -> (i32, i32, i32, i32) {
    let lane = |v: isize, shift: u32| i32::from((v >> shift) as u16 as i16);
    let (l, t) = (lane(pos, 0), lane(pos, 16));
    (l, t, l + lane(size, 0), t + lane(size, 16))
}

#[test]
fn the_two_replies_give_the_rect_back() {
    for rect in [
        (2380, 0, 2420, 48),
        // A bar on the monitor left of the primary: negative x.
        (-2560 + 100, 0, -2560 + 140, 48),
        (-2400, 12, -2352, 76),
    ] {
        let (pos, size) = (reply(Op::Position, rect), reply(Op::Size, rect));
        assert_eq!(rect_shell32_makes(pos, size), rect);
        assert!(pos > 0 && size > 0, "never 0: that is `E_FAIL`");
    }
}

#[test]
fn the_probe_values_decode_as_observed() {
    // op 2 gave (x -2400, y 40), op 1 gave (w 48, h 64): the probe read back {-2400, 40, -2352, 104}.
    let pos = ((40u32 << 16) | (-2400i32 as u16 as u32)) as isize;
    let size = ((64u32 << 16) | 48) as isize;
    assert_eq!(reply(Op::Position, (-2400, 40, -2352, 104)), pos);
    assert_eq!(reply(Op::Size, (-2400, 40, -2352, 104)), size);
}

#[test]
fn values_outside_16_bits_are_clamped_and_zero_is_never_sent() {
    assert_eq!(
        reply(Op::Position, (100_000, -100_000, 100_010, -99_990)),
        (((i16::MIN as u16 as u32) << 16) | i16::MAX as u32) as isize
    );
    assert_eq!(reply(Op::Position, (0, 0, 10, 10)), 1, "(0, 0) is `E_FAIL`");
    assert_eq!(reply(Op::Size, (5, 5, 5, 5)), (1 << 16) | 1, "at least 1x1");
}
