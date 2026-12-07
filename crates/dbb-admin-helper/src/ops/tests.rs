use super::*;

#[test]
fn a_handle_that_is_no_window_is_not_usable_and_no_command_touches_it() {
    // No window has this handle: every command answers NotUsable without calling anything on it.
    let mut ops = Ops;
    for c in [
        Command::Activate {
            hwnd: 0x7ffffff0,
            escalate: true,
            restored: false,
        },
        Command::Activate {
            hwnd: 0x7ffffff0,
            escalate: false,
            restored: true,
        },
        Command::Minimize { hwnd: 0x7ffffff0 },
    ] {
        assert_eq!(ops.handle(c).status, Status::NotUsable, "{c:?}");
    }
}

#[test]
fn the_helper_never_makes_the_plain_call() {
    // This process holds no right to the foreground: a refused plain call would flash the taskbar button.
    let req = request(0x10, 0x11, true, false);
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
    let off = request(0x10, 0x10, false, false);
    assert!(!off.entitled && !off.z_order);
    let on = request(0x10, 0x10, true, false);
    assert!(
        on.entitled && on.z_order,
        "the last resort is part of the ladder"
    );
}

#[test]
fn the_helper_restores_unless_the_shell_already_did() {
    assert!(request(0x10, 0x10, true, false).restore);
    assert!(!request(0x10, 0x10, true, true).restore);
    assert!(!request(0x10, 0x10, false, true).restore);
}

/// A system where nothing works and the target is minimised; every call that changes anything is recorded.
#[derive(Default)]
struct Refusing {
    calls: Vec<String>,
}

impl dbb_activate::Os for Refusing {
    fn foreground(&mut self) -> dbb_activate::Hwnd {
        0x99
    }
    fn current_thread(&mut self) -> u32 {
        1
    }
    fn thread_of(&mut self, _: dbb_activate::Hwnd) -> u32 {
        7
    }
    fn hung(&mut self, _: dbb_activate::Hwnd) -> bool {
        false
    }
    fn own(&mut self, _: dbb_activate::Hwnd) -> bool {
        false
    }
    fn minimized(&mut self, _: dbb_activate::Hwnd) -> bool {
        true
    }
    fn restore(&mut self, _: dbb_activate::Hwnd, activate: bool) -> bool {
        self.calls.push(
            if activate {
                "restore"
            } else {
                "show_noactivate"
            }
            .into(),
        );
        true
    }
    fn set_foreground(&mut self, _: dbb_activate::Hwnd) -> Result<(), u32> {
        self.calls.push("set_foreground".into());
        Err(5)
    }
    fn attach(&mut self, _: u32) -> bool {
        self.calls.push("attach".into());
        false
    }
    fn detach(&mut self, _: u32) -> bool {
        self.calls.push("detach".into());
        true
    }
    fn to_top(&mut self, _: dbb_activate::Hwnd) {
        self.calls.push("to_top".into());
    }
    fn inject(&mut self, _: bool) -> bool {
        self.calls.push("inject".into());
        true
    }
    fn raise_top(&mut self, w: dbb_activate::Hwnd) -> bool {
        self.calls.push(format!("raise {w:#x}"));
        true
    }
    fn entitled(&mut self) -> bool {
        true
    }
    fn pause(&mut self) {}
}

#[test]
fn with_escalate_off_the_window_is_shown_without_activation_and_nothing_else_is_called() {
    // The user typed since the click: no SW_RESTORE (a refusal flashes the taskbar button), no attach, no keys, no raise.
    let mut os = Refusing::default();
    let report = ladder::run(&mut os, &request(0x10, 0x10, false, false));
    assert_eq!(os.calls, ["show_noactivate"]);
    assert_eq!(report.way, Way::Failed);
    assert_eq!(status_of(report.way), Status::Refused);
}

#[test]
fn a_window_the_shell_restored_gets_no_second_restore_not_even_from_the_last_resort() {
    let mut os = Refusing::default();
    let report = ladder::run(&mut os, &request(0x10, 0x10, true, true));
    assert!(
        !os.calls
            .iter()
            .any(|c| c.contains("restore") || c == "show_noactivate"),
        "{:?}",
        os.calls
    );
    assert_eq!(report.way, Way::Raised);
}

#[test]
fn with_escalate_on_the_ladder_restores_goes_up_the_rungs_and_ends_with_the_raise() {
    let mut os = Refusing::default();
    let report = ladder::run(&mut os, &request(0x10, 0x10, true, false));
    assert_eq!(os.calls[0], "restore", "SW_RESTORE: the click is current");
    assert_eq!(
        os.calls.iter().filter(|c| *c == "set_foreground").count(),
        2,
        "no plain call before the attach: only the two after the keys (right away, and after the first pause)"
    );
    assert!(os.calls.contains(&"inject".to_string()));
    assert_eq!(os.calls.last().map(String::as_str), Some("raise 0x10"));
    assert_eq!(report.way, Way::Raised);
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
                alt_held: false,
                sent: true,
                taken: true,
            },
        ],
    };
    let reply = reply_of(&report);
    assert_eq!(reply.status, Status::Ok);
    assert!(reply.detail.contains("attach front thread 7: not attached"));
    assert!(reply.detail.contains("inject Alt tap: sent, plain taken"));
    assert!(reply.detail.len() <= dbb_admin_helper::protocol::MAX_DETAIL);
}
