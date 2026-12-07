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
        },
        Command::Minimize { hwnd: 0x7ffffff0 },
        Command::Restore { hwnd: 0x7ffffff0 },
    ] {
        assert_eq!(ops.handle(c).status, Status::NotUsable, "{c:?}");
    }
}
