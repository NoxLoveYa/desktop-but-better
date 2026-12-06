use super::*;
use crate::tray::payload::synth::{build, Spec};
use crate::tray::payload::{parse, NIF_GUID, NIM_ADD, NIM_SETVERSION};
use crate::tray::rect::build_request;

fn packet(message: u32, f: impl FnOnce(&mut Spec)) -> Packet {
    let mut s = Spec {
        message,
        ..Spec::default()
    };
    f(&mut s);
    parse(&build(&s)).unwrap()
}

#[test]
fn a_chatty_app_gets_a_few_lines_and_the_rest_wait() {
    let mut log = CallLog::default();
    let lines = (0..100)
        .filter(|i| log.allow(10, Kind::Chatter, 1_000 + i * 100))
        .count();
    assert_eq!(lines, 3, "3 at once, nothing more in 10 s");
    assert!(
        log.allow(10, Kind::Chatter, 1_000 + 30_000),
        "a line again after the refill time"
    );
}

#[test]
fn structural_calls_are_not_held_back_by_chatter_and_each_app_has_its_own_budget() {
    let mut log = CallLog::default();
    for _ in 0..3 {
        assert!(log.allow(10, Kind::Chatter, 0));
    }
    assert!(!log.allow(10, Kind::Chatter, 0));
    for _ in 0..24 {
        assert!(
            log.allow(10, Kind::Structural, 0),
            "structural has its own bucket"
        );
    }
    assert!(!log.allow(10, Kind::Structural, 0));
    assert!(
        log.allow(11, Kind::Structural, 0),
        "another app starts fresh"
    );
    assert!(log.allow(10, Kind::Structural, 2_000), "one more after 2 s");
}

#[test]
fn senders_beyond_the_table_share_one_budget() {
    let mut log = CallLog::default();
    for pid in 1..=MAX_SENDERS as u32 {
        assert!(log.allow(pid, Kind::Chatter, 0));
    }
    // Two unknown senders (and pid 0) draw on the same three lines.
    let granted = (1000..1010)
        .filter(|pid| log.allow(*pid, Kind::Chatter, 0))
        .count();
    assert_eq!(granted, 3);
    assert!(!log.allow(0, Kind::Chatter, 0));
    assert_eq!(log.senders.len(), MAX_SENDERS + 1);
}

#[test]
fn a_sender_idle_for_five_minutes_is_forgotten_and_a_busy_one_is_kept() {
    let mut log = CallLog::default();
    for pid in 1..=MAX_SENDERS as u32 {
        assert!(log.allow(pid, Kind::Chatter, 1_000));
    }
    assert_eq!(log.senders.len(), MAX_SENDERS);
    // Process 1 keeps calling; the others fall silent.
    for t in [100_000, 200_000, 300_000] {
        log.allow(1, Kind::Chatter, t);
    }
    let later = 1_000 + IDLE_MS + SWEEP_EVERY_MS;
    log.allow(1, Kind::Chatter, later);
    assert_eq!(log.senders.len(), 1, "only the sender that still calls");
    // A new process gets a budget of its own: the table has room again.
    assert!(log.allow(9_999, Kind::Chatter, later));
    assert_eq!(log.senders.len(), 2);
}

#[test]
fn only_a_modify_is_chatter() {
    assert_eq!(Kind::of_message(NIM_MODIFY), Kind::Chatter);
    assert_eq!(Kind::of_message(NIM_ADD), Kind::Structural);
    assert_eq!(Kind::of_message(NIM_SETVERSION), Kind::Structural);
}

#[test]
fn a_call_is_described_with_what_decides_the_encoding_and_never_the_tip() {
    let p = packet(NIM_SETVERSION, |s| {
        s.flags = NIF_GUID;
        s.version_or_timeout = 4;
        s.guid = [0xab; 16];
        s.tip = "private words".into();
    });
    let text = describe_packet(&p);
    assert!(
        text.starts_with("NIM_SETVERSION x64 V4 cb 976 hwnd 0x10432 uid 7 flags GUID callback"),
        "{text}"
    );
    assert!(
        text.contains(" u 4 guid abababababababababababababababab"),
        "{text}"
    );
    assert!(!text.contains("private"), "{text}");
    let plain = describe_packet(&packet(NIM_ADD, |_| {}));
    assert!(plain.contains("flags MESSAGE|ICON|TIP"), "{plain}");
    assert!(plain.contains("guid -"), "{plain}");
}

#[test]
fn a_rectangle_request_and_its_reply_are_described() {
    let r = crate::tray::rect::parse_request(&build_request(2, 0x1234, 9, [0; 16])).unwrap();
    assert_eq!(
        describe_request(&r),
        "GetRect position hwnd 0x1234 uid 9 guid -"
    );
    // The lanes are signed: a monitor left of the primary one shows a negative x.
    assert_eq!(
        describe_reply(crate::tray::rect::reply(
            Op::Position,
            (-2560 + 40, 3, -2500, 30)
        )),
        "(-2520, 3)"
    );
    assert_eq!(
        describe_reply(crate::tray::rect::reply(Op::Size, (100, 3, 124, 31))),
        "(24, 28)"
    );
    assert_eq!(describe_reply(0), "0 (unknown icon)");
}
