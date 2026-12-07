use super::*;

fn flags(front: bool, target: bool) -> Flags {
    Flags {
        join_front: front,
        join_target: target,
    }
}

#[test]
fn the_front_thread_comes_first_then_the_target() {
    let v = joins(flags(true, true), 1, (10, false), (20, false));
    assert_eq!(v, vec![("front", 10), ("target", 20)]);
}

#[test]
fn only_what_the_request_allows_is_joined() {
    assert_eq!(
        joins(flags(false, true), 1, (10, false), (20, false)),
        vec![("target", 20)]
    );
    assert_eq!(
        joins(flags(true, false), 1, (10, false), (20, false)),
        vec![("front", 10)]
    );
    assert!(joins(flags(false, false), 1, (10, false), (20, false)).is_empty());
}

#[test]
fn a_hung_thread_is_never_joined() {
    assert_eq!(
        joins(flags(true, true), 1, (10, true), (20, false)),
        vec![("target", 20)]
    );
    assert_eq!(
        joins(flags(true, true), 1, (10, false), (20, true)),
        vec![("front", 10)]
    );
}

#[test]
fn this_thread_and_a_repeated_thread_are_left_out() {
    assert!(joins(flags(true, true), 10, (10, false), (10, false)).is_empty());
    assert_eq!(
        joins(flags(true, true), 1, (10, false), (10, false)),
        vec![("front", 10)]
    );
    assert!(joins(flags(true, true), 1, (0, false), (0, false)).is_empty());
}

#[test]
fn a_handle_that_is_no_window_is_not_usable_and_no_command_touches_it() {
    // No window has this handle: every command answers NotUsable without calling anything on it.
    let mut ops = Ops;
    for c in [
        Command::Activate {
            hwnd: 0x7ffffff0,
            flags: flags(true, true),
            front: 0x1234,
        },
        Command::Minimize { hwnd: 0x7ffffff0 },
        Command::Restore { hwnd: 0x7ffffff0 },
    ] {
        assert_eq!(ops.handle(c).status, Status::NotUsable, "{c:?}");
    }
}

#[test]
fn a_join_needs_the_foreground_window_the_flags_were_judged_on() {
    assert_eq!(front_unchanged(0x1234, 0x1234), Ok(()));
    assert_eq!(
        front_unchanged(0, 0),
        Ok(()),
        "no front window then, none now"
    );
    let why = front_unchanged(0x1234, 0x99).unwrap_err();
    assert!(why.contains("0x1234") && why.contains("0x99"), "{why}");
    assert!(
        front_unchanged(0, 0x99).is_err(),
        "a window appeared in front"
    );
    assert!(
        front_unchanged(0x1234, 0).is_err(),
        "the front window went away"
    );
}

const FRONT: i64 = 0x1234;

#[test]
fn the_foreground_still_the_front_window_keeps_the_joins_and_the_raise() {
    let d = decide(flags(true, true), FRONT, FRONT);
    assert_eq!(d.flags, flags(true, true));
    assert!(d.raise && !d.front_fullscreen && d.note.is_none());
    assert_eq!(d.judged_on, FRONT);
}

#[test]
fn a_null_foreground_joins_only_the_target_and_still_raises() {
    // The report of 2026-12-07: dbb-shell named a front window, the helper read NULL.
    let d = decide(flags(true, true), FRONT, 0);
    assert_eq!(d.flags, flags(false, true), "no front thread to join");
    assert!(
        d.raise,
        "nothing is in front that a fullscreen rule is about"
    );
    assert_eq!(d.judged_on, 0, "later joins need it to stay NULL");
    assert!(d.note.unwrap().contains("NULL"));
}

#[test]
fn a_null_foreground_after_a_fullscreen_front_joins_the_target_but_never_raises() {
    let d = decide(flags(false, true), FRONT, 0);
    assert_eq!(d.flags, flags(false, true));
    assert!(d.front_fullscreen && !d.raise);
}

#[test]
fn another_foreground_window_than_the_judged_one_joins_and_raises_nothing() {
    for now in [0x99, -0x1000] {
        let d = decide(flags(true, true), FRONT, now);
        assert_eq!(d.flags, flags(false, false), "{now:#x}");
        assert!(
            !d.raise,
            "{now:#x}: it may be a fullscreen app never judged"
        );
        assert!(d.note.unwrap().contains("changed"));
    }
    // dbb-shell saw none in front, a window is there now.
    let d = decide(flags(false, true), 0, 0x99);
    assert_eq!((d.flags, d.raise), (flags(false, false), false));
}

#[test]
fn a_fullscreen_front_window_still_in_front_joins_the_target_only_and_raises_nothing() {
    let d = decide(flags(false, true), FRONT, FRONT);
    assert_eq!(d.flags, flags(false, true));
    assert!(d.front_fullscreen, "no BringWindowToTop either");
    assert!(!d.raise, "it would cover the game");
}

#[test]
fn no_front_window_then_and_none_now_joins_the_target_and_raises() {
    let d = decide(flags(false, true), 0, 0);
    assert_eq!(d.flags, flags(false, true));
    assert!(d.raise && !d.front_fullscreen);
}

#[test]
fn no_join_allowed_calls_nothing_whatever_the_foreground_is() {
    // `attach` off in dbb-shell (other input since the click), or a fullscreen front and target: the request names no front.
    for now in [0, 0x99, FRONT] {
        let d = decide(flags(false, false), 0, now);
        assert_eq!(d.flags, flags(false, false), "{now:#x}");
        assert!(!d.raise, "{now:#x}");
        assert!(d.note.is_some());
    }
}

#[test]
fn a_front_join_is_never_in_the_decision_when_the_front_changed_or_is_null() {
    for now in [0, 0x99] {
        assert!(!decide(flags(true, true), FRONT, now).flags.join_front);
    }
}

#[test]
fn a_topmost_window_stays_topmost() {
    assert!(topmost(WS_EX_TOPMOST.0 | 0x100));
    assert!(!topmost(0x100));
}

#[test]
fn no_path_makes_a_plain_foreground_call() {
    // `SetForegroundWindow` is wrapped once, and the wrapper has one caller: the attached call. A plain call is refused by
    // Windows and flashes the taskbar button of the target (the report of 2026-12-07).
    let src = include_str!("../ops.rs");
    let code: String = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let code = code.split("#[cfg(test)]").next().unwrap();
    assert_eq!(code.matches("SetForegroundWindow(w)").count(), 1);
    assert_eq!(
        code.matches("set_foreground(").count(),
        2,
        "its definition and the attached call"
    );
    assert_eq!(
        code.matches("attached_set(").count(),
        2,
        "its definition and the join loop"
    );
    let at = code.find("fn attached_set").unwrap();
    let call = code.find("let taken = set_foreground(w)").unwrap();
    assert!(call > at && code[at..call].contains("AttachThreadInput(ours, other, true)"));
}
