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
