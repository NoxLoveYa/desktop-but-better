use super::*;
use dbb_win::tray::payload::synth::{build, Spec};
use dbb_win::tray::payload::{parse, NIM_SETVERSION};
use dbb_win::tray::rect::{build_request, parse_request};

fn version_call() -> Seen {
    let p = parse(&build(&Spec {
        message: NIM_SETVERSION,
        version_or_timeout: 4,
        flags: 0,
        ..Spec::default()
    }))
    .unwrap();
    Seen::Tray(Box::new(p), Outcome::VersionSet(4))
}

#[test]
fn a_tray_call_says_what_it_was_what_the_table_made_of_it_and_what_explorer_said() {
    let line = text(&version_call(), None, Some(1));
    assert!(line.starts_with("NIM_SETVERSION x64 V4 "), "{line}");
    assert!(line.contains(" u 4 "), "{line}");
    assert!(line.ends_with("-> VersionSet(4); explorer 1"), "{line}");
    assert!(text(&version_call(), None, None)
        .ends_with("explorer no reply (no explorer window, no answer in time, or too deep)"));
}

#[test]
fn a_rectangle_request_says_who_answered_and_with_what() {
    let request = parse_request(&build_request(2, 0x40, 3, [0; 16])).unwrap();
    let seen = Seen::Rect(request);
    let ours = dbb_win::tray::rect::reply(dbb_win::tray::rect::Op::Position, (-2520, 3, -2500, 30));
    assert_eq!(
        text(&seen, Some(ours), None),
        "GetRect position hwnd 0x40 uid 3 guid -; answered here (-2520, 3)"
    );
    let forwarded = text(&seen, None, Some(0));
    assert!(
        forwarded.ends_with("forwarded, explorer 0 (unknown icon)"),
        "{forwarded}"
    );
}

#[test]
fn what_we_do_not_understand_is_still_named() {
    let bad = Seen::BadTray {
        why: "too short (3 bytes)".into(),
        size: 3,
    };
    assert_eq!(
        text(&bad, None, Some(0)),
        "a tray payload we do not understand (too short (3 bytes), 3 bytes); explorer 0"
    );
    let bar = Seen::Other { dw: 0, size: 64 };
    assert_eq!(
        text(&bar, None, Some(1)),
        "WM_COPYDATA dwData 0 size 64; explorer 1"
    );
}
