use super::*;

#[test]
fn a_handle_that_is_no_window_is_not_usable_and_no_command_touches_it() {
    // No window has this handle: every command answers NotUsable without calling anything on it.
    let mut ops = Ops;
    for c in [
        Command::Activate {
            hwnd: 0x7ffffff0,
            escalate: true,
        },
        Command::Activate {
            hwnd: 0x7ffffff0,
            escalate: false,
        },
        Command::Minimize { hwnd: 0x7ffffff0 },
    ] {
        assert_eq!(ops.handle(c).status, Status::NotUsable, "{c:?}");
    }
}

#[test]
fn the_helper_never_makes_the_plain_call() {
    // This process holds no right to the foreground: a refused plain call would flash the taskbar button.
    let req = request(0x10, 0x11, true);
    assert!(!req.plain);
    assert_eq!((req.hwnd, req.foreground_to), (0x10, 0x11));
    assert_eq!(
        req.waits,
        ladder::WAIT_TICKS,
        "the helper may wait: it has no UI"
    );
}

#[test]
fn without_escalate_only_the_restore_may_run() {
    let off = request(0x10, 0x10, false);
    assert!(!off.entitled && !off.z_order);
    let on = request(0x10, 0x10, true);
    assert!(
        on.entitled && on.z_order,
        "the last resort is part of the ladder"
    );
}

#[test]
fn the_status_follows_whether_the_window_is_in_front() {
    for way in [
        Way::Plain,
        Way::Attached,
        Way::AttachedTarget,
        Way::Injected,
    ] {
        assert_eq!(status_of(way), Status::Ok, "{way:?}");
    }
    for way in [Way::Raised, Way::Failed] {
        assert_eq!(status_of(way), Status::Refused, "{way:?}");
    }
}

#[test]
fn the_reply_carries_the_steps_and_fits_the_wire() {
    let report = Report {
        way: Way::Injected,
        before: "0x10 pid 4 (other)".into(),
        after: "0x30 pid 8 (other)".into(),
        steps: vec![
            dbb_activate::Step::Join {
                join: dbb_activate::Join::Front,
                thread: 7,
                outcome: dbb_activate::Joined::NotAttached,
                detach_failed: false,
            },
            dbb_activate::Step::Inject {
                sent: true,
                taken: true,
            },
        ],
    };
    let reply = reply_of(&report);
    assert_eq!(reply.status, Status::Ok);
    assert!(reply.detail.contains("attach front thread 7: not attached"));
    assert!(reply.detail.contains("inject Alt+Ctrl: sent, plain taken"));
    assert!(reply.detail.len() <= dbb_admin_helper::protocol::MAX_DETAIL);
}
