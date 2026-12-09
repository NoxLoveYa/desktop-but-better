use super::*;
use dbb_launcher::winkey::{Cmd, Trigger};

fn round(cmd: Cmd, tick: u32) -> (Cmd, u32) {
    let (w, l) = encode(cmd, tick);
    decode(w, l)
}

#[test]
fn every_command_survives_the_message() {
    for cmd in [
        Cmd::Open {
            seq: 1,
            trigger: Trigger::WinKey,
        },
        Cmd::Open {
            seq: 7,
            trigger: Trigger::CtrlEsc,
        },
        Cmd::Close { seq: 9 },
        Cmd::Open {
            seq: u32::MAX,
            trigger: Trigger::WinKey,
        },
        Cmd::Close { seq: u32::MAX },
    ] {
        for tick in [0, 1, 123_456, u32::MAX] {
            assert_eq!(round(cmd, tick), (cmd, tick), "{cmd:?} at {tick}");
        }
    }
}

#[test]
fn the_number_and_the_code_fill_one_word_and_the_tick_the_other() {
    let (w, l) = encode(
        Cmd::Open {
            seq: 5,
            trigger: Trigger::CtrlEsc,
        },
        77,
    );
    assert_eq!(w, 5 | 2 << 32);
    assert_eq!(l, 77);
    assert_eq!(encode(Cmd::Close { seq: 5 }, 0).0, 5 | 3 << 32);
}

#[test]
fn a_code_this_build_does_not_know_never_opens() {
    for code in [0usize, 4, 99] {
        let (cmd, tick) = decode(12 | code << 32, 40);
        assert_eq!((cmd, tick), (Cmd::Close { seq: 12 }, 40), "code {code}");
    }
}

#[test]
fn a_flush_carries_its_number_and_whether_the_panel_has_the_foreground() {
    for seq in [0, 1, 41, u32::MAX] {
        for to_panel in [false, true] {
            assert_eq!(
                decode_flush(encode_flush(seq, to_panel)),
                (seq, to_panel),
                "seq {seq}, to_panel {to_panel}"
            );
        }
    }
    assert_eq!(
        encode_flush(5, false),
        5,
        "a bare number is a flush to nobody"
    );
}
