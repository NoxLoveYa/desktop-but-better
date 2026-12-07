use super::*;

fn every_request() -> Vec<Request> {
    vec![
        Request::Hello,
        Request::Command(Command::Activate {
            hwnd: 0x164c0f7a,
            escalate: false,
            restored: false,
        }),
        Request::Command(Command::Activate {
            hwnd: 0x164c0f7a,
            escalate: true,
            restored: false,
        }),
        Request::Command(Command::Activate {
            hwnd: 0x164c0f7a,
            escalate: false,
            restored: true,
        }),
        Request::Command(Command::Activate {
            hwnd: -0x1000,
            escalate: true,
            restored: true,
        }),
        Request::Command(Command::Minimize { hwnd: 7 }),
        Request::Command(Command::Minimize {
            hwnd: i64::from(i32::MAX),
        }),
    ]
}

#[test]
fn the_version_is_four_and_a_request_is_twenty_bytes() {
    // Versions 3 (no `restored` flag), 2 (28 bytes, join flags, a front window) and 1 are out of date: the client says so
    // and falls back.
    assert_eq!(VERSION, 4);
    assert_eq!(REQUEST_LEN, 20);
}

#[test]
fn every_request_round_trips() {
    for r in every_request() {
        let m = encode_request(&r);
        assert_eq!(m.len(), REQUEST_LEN);
        assert_eq!(decode_request(&m), Ok(r), "{r:?}");
    }
}

#[test]
fn the_handshake_is_a_hello_that_names_the_version() {
    let m = encode_request(&Request::Hello);
    assert_eq!(&m[0..4], b"DBBA");
    assert_eq!(u32::from_le_bytes([m[4], m[5], m[6], m[7]]), VERSION);
    assert_eq!(decode_request(&m), Ok(Request::Hello));
    // A hello carries no flag and no window.
    let mut flagged = m;
    flagged[9] = 1;
    assert_eq!(decode_request(&flagged), Err(DecodeError::Flags(1)));
    let mut windowed = m;
    windowed[12] = 9;
    assert_eq!(decode_request(&windowed), Err(DecodeError::Handle(9)));
}

#[test]
fn a_message_of_the_wrong_length_is_refused() {
    let m = encode_request(&Request::Hello);
    assert_eq!(decode_request(&[]), Err(DecodeError::Length(0)));
    assert_eq!(decode_request(&m[..7]), Err(DecodeError::Length(7)));
    assert_eq!(decode_request(&m[..19]), Err(DecodeError::Length(19)));
    let mut long = m.to_vec();
    long.push(0);
    assert_eq!(decode_request(&long), Err(DecodeError::Length(21)));
}

#[test]
fn a_wrong_magic_is_refused() {
    let mut m = encode_request(&Request::Hello);
    m[0] = b'X';
    assert_eq!(decode_request(&m), Err(DecodeError::Magic));
}

#[test]
fn another_version_is_reported_as_such_before_anything_else() {
    let mut m = encode_request(&Request::Command(Command::Minimize { hwnd: 5 }));
    m[4..8].copy_from_slice(&(VERSION + 1).to_le_bytes());
    // Even with garbage after the header: the client must learn that it is out of date.
    m[8] = 99;
    assert_eq!(decode_request(&m), Err(DecodeError::Version(VERSION + 1)));
}

#[test]
fn another_version_is_reported_whatever_the_length() {
    // A version 2 client sends 28 bytes, a version 1 or 3 client 20 (the length of this version): all learn they are out of
    // date.
    for version in [1u32, 2, 3] {
        for len in [20usize, 28, 40] {
            let mut m = vec![0u8; len];
            m[0..4].copy_from_slice(b"DBBA");
            m[4..8].copy_from_slice(&version.to_le_bytes());
            assert_eq!(
                decode_request(&m),
                Err(DecodeError::Version(version)),
                "{version} {len}"
            );
        }
    }
}

#[test]
fn an_unknown_operation_is_refused() {
    // 3 was Restore in version 2: it does not exist any more.
    for op in [3u8, 4, 5, 0x7f, 0xff] {
        let mut m = encode_request(&Request::Hello);
        m[8] = op;
        assert_eq!(decode_request(&m), Err(DecodeError::Operation(op)));
    }
}

#[test]
fn reserved_bytes_must_be_zero() {
    for at in [10usize, 11] {
        let mut m = encode_request(&Request::Command(Command::Minimize { hwnd: 5 }));
        m[at] = 1;
        assert_eq!(decode_request(&m), Err(DecodeError::Reserved));
    }
}

#[test]
fn undefined_flags_are_refused_and_only_activate_takes_one() {
    let mut m = encode_request(&Request::Command(Command::Activate {
        hwnd: 5,
        escalate: false,
        restored: false,
    }));
    for bad in [4u8, 5, 8, 0x80] {
        m[9] = bad;
        assert_eq!(decode_request(&m), Err(DecodeError::Flags(bad)));
    }
    for (flags, escalate, restored) in [
        (1u8, true, false),
        (2, false, true),
        (3, true, true),
        (0, false, false),
    ] {
        m[9] = flags;
        assert_eq!(
            decode_request(&m),
            Ok(Request::Command(Command::Activate {
                hwnd: 5,
                escalate,
                restored
            })),
            "{flags}"
        );
    }
    for r in [
        Request::Hello,
        Request::Command(Command::Minimize { hwnd: 5 }),
    ] {
        let mut m = encode_request(&r);
        m[9] = 1;
        assert_eq!(decode_request(&m), Err(DecodeError::Flags(1)), "{r:?}");
    }
}

#[test]
fn a_command_needs_a_window_handle_and_hello_takes_none() {
    for zero in [
        Command::Activate {
            hwnd: 0,
            escalate: true,
            restored: false,
        },
        Command::Minimize { hwnd: 0 },
    ] {
        let m = encode_request(&Request::Command(zero));
        assert_eq!(decode_request(&m), Err(DecodeError::Handle(0)), "{zero:?}");
    }
}

#[test]
fn a_handle_outside_the_32_significant_bits_is_refused() {
    for h in [1i64 << 32, i64::MAX, i64::MIN, i64::from(i32::MAX) + 1] {
        for command in [
            Command::Minimize { hwnd: h },
            Command::Activate {
                hwnd: h,
                escalate: true,
                restored: true,
            },
        ] {
            let m = encode_request(&Request::Command(command));
            assert_eq!(decode_request(&m), Err(DecodeError::Handle(h)), "{h:#x}");
        }
    }
}

#[test]
fn a_sign_extended_handle_is_one() {
    // 64-bit Windows sign-extends a handle with the top bit set.
    let h = i64::from(0xFFFF_F000u32 as i32);
    let m = encode_request(&Request::Command(Command::Minimize { hwnd: h }));
    assert_eq!(
        decode_request(&m),
        Ok(Request::Command(Command::Minimize { hwnd: h }))
    );
}

#[test]
fn the_command_names_the_window_and_itself() {
    let c = Command::Activate {
        hwnd: 3,
        escalate: false,
        restored: false,
    };
    assert_eq!((c.hwnd(), c.name()), (3, "activate"));
    assert_eq!(Command::Minimize { hwnd: 4 }.name(), "minimize");
}

#[test]
fn every_status_round_trips_in_a_reply() {
    for status in [
        Status::Ok,
        Status::Refused,
        Status::NotUsable,
        Status::Malformed,
        Status::Version,
        Status::Rejected,
    ] {
        let r = Reply::new(status, "front before 0x1 pid 4; plain ok");
        assert_eq!(decode_reply(&encode_reply(&r)), Some(r));
    }
}

#[test]
fn a_reply_carries_the_helpers_own_version() {
    assert_eq!(Reply::new(Status::Ok, "").version, VERSION);
}

#[test]
fn a_long_detail_is_cut_on_a_character_boundary() {
    let r = Reply::new(Status::Refused, "é".repeat(150));
    let back = decode_reply(&encode_reply(&r)).unwrap();
    assert!(back.detail.len() <= MAX_DETAIL);
    assert!(back.detail.chars().all(|c| c == 'é'));
    assert_eq!(back.detail.len(), 200);
}

#[test]
fn a_malformed_reply_is_none() {
    let good = encode_reply(&Reply::new(Status::Ok, "ok"));
    assert!(decode_reply(&good).is_some());
    assert_eq!(decode_reply(&good[..9]), None);
    assert_eq!(decode_reply(&good[..good.len() - 1]), None, "short detail");
    let mut long = good.clone();
    long.push(b'x');
    assert_eq!(decode_reply(&long), None, "trailing byte");
    let mut bad_magic = good.clone();
    bad_magic[0] = 0;
    assert_eq!(decode_reply(&bad_magic), None);
    let mut bad_status = good.clone();
    bad_status[8] = 77;
    assert_eq!(decode_reply(&bad_status), None);
    let mut not_utf8 = encode_reply(&Reply::new(Status::Ok, "ab"));
    let n = not_utf8.len();
    not_utf8[n - 1] = 0xff;
    assert_eq!(decode_reply(&not_utf8), None);
}
