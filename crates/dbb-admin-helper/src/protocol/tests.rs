use super::*;

fn every_request() -> Vec<Request> {
    let both = Flags {
        join_front: true,
        join_target: true,
    };
    vec![
        Request::Hello,
        Request::Command(Command::Activate {
            hwnd: 0x164c0f7a,
            flags: Flags::default(),
            front: 0,
        }),
        Request::Command(Command::Activate {
            hwnd: 0x164c0f7a,
            flags: both,
            front: 0x2a0b1c,
        }),
        Request::Command(Command::Activate {
            hwnd: -0x1000,
            flags: Flags {
                join_front: false,
                join_target: true,
            },
            front: 0,
        }),
        Request::Command(Command::Minimize { hwnd: 7 }),
        Request::Command(Command::Restore {
            hwnd: i64::from(i32::MAX),
        }),
    ]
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
fn a_message_of_the_wrong_length_is_refused() {
    let m = encode_request(&Request::Hello);
    assert_eq!(decode_request(&[]), Err(DecodeError::Length(0)));
    assert_eq!(decode_request(&m[..7]), Err(DecodeError::Length(7)));
    assert_eq!(decode_request(&m[..27]), Err(DecodeError::Length(27)));
    let mut long = m.to_vec();
    long.push(0);
    assert_eq!(decode_request(&long), Err(DecodeError::Length(29)));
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
fn an_unknown_operation_is_refused() {
    for op in [4u8, 5, 0x7f, 0xff] {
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
fn undefined_flags_are_refused_and_only_activate_takes_flags() {
    let mut m = encode_request(&Request::Command(Command::Activate {
        hwnd: 5,
        flags: Flags::default(),
        front: 0,
    }));
    m[9] = 4;
    assert_eq!(decode_request(&m), Err(DecodeError::Flags(4)));
    for r in [
        Request::Hello,
        Request::Command(Command::Minimize { hwnd: 5 }),
        Request::Command(Command::Restore { hwnd: 5 }),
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
            flags: Flags::default(),
            front: 0,
        },
        Command::Minimize { hwnd: 0 },
        Command::Restore { hwnd: 0 },
    ] {
        let m = encode_request(&Request::Command(zero));
        assert_eq!(decode_request(&m), Err(DecodeError::Handle(0)), "{zero:?}");
    }
    let mut m = encode_request(&Request::Hello);
    m[12] = 9;
    assert_eq!(decode_request(&m), Err(DecodeError::Handle(9)));
}

#[test]
fn another_version_is_reported_whatever_the_length() {
    // A version 1 client sends 20 bytes, a future one more: both learn that they are out of date.
    for len in [20usize, 28, 40] {
        let mut m = vec![0u8; len];
        m[0..4].copy_from_slice(b"DBBA");
        m[4..8].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(decode_request(&m), Err(DecodeError::Version(1)), "{len}");
    }
}

#[test]
fn the_front_window_is_a_handle_or_zero_and_only_an_activation_has_one() {
    let activate = |flags, front| {
        encode_request(&Request::Command(Command::Activate {
            hwnd: 5,
            flags,
            front,
        }))
    };
    let target = Flags {
        join_front: false,
        join_target: true,
    };
    // No front window and a target join: the target is joined while there still is none.
    assert!(decode_request(&activate(target, 0)).is_ok());
    for bad in [1i64 << 32, i64::MAX, i64::MIN] {
        assert_eq!(
            decode_request(&activate(target, bad)),
            Err(DecodeError::Handle(bad)),
            "{bad:#x}"
        );
    }
    for r in [
        Request::Command(Command::Minimize { hwnd: 5 }),
        Request::Command(Command::Restore { hwnd: 5 }),
        Request::Hello,
    ] {
        let mut m = encode_request(&r);
        m[20] = 7;
        assert_eq!(decode_request(&m), Err(DecodeError::Handle(7)), "{r:?}");
    }
}

#[test]
fn joining_the_front_thread_names_the_front_window() {
    let both = Flags {
        join_front: true,
        join_target: true,
    };
    let m = encode_request(&Request::Command(Command::Activate {
        hwnd: 5,
        flags: both,
        front: 0,
    }));
    assert_eq!(decode_request(&m), Err(DecodeError::Flags(3)));
}

#[test]
fn a_handle_outside_the_32_significant_bits_is_refused() {
    for h in [1i64 << 32, i64::MAX, i64::MIN, i64::from(i32::MAX) + 1] {
        let m = encode_request(&Request::Command(Command::Restore { hwnd: h }));
        assert_eq!(decode_request(&m), Err(DecodeError::Handle(h)), "{h:#x}");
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
        flags: Flags::default(),
        front: 0,
    };
    assert_eq!((c.hwnd(), c.name()), (3, "activate"));
    assert_eq!(Command::Minimize { hwnd: 4 }.name(), "minimize");
    assert_eq!(Command::Restore { hwnd: 5 }.name(), "restore");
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
