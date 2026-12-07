#[cfg(panic = "unwind")]
use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::tray::host::explorer::{
    arms_check, explorer_hook_pid, is_restart, needs_rehook, EVENT_OBJECT_REORDER,
    EVENT_SYSTEM_FOREGROUND,
};
use crate::tray::host::steps::{
    broadcast_target, needs_raise, run_steps, taskbar_class, window_target, OncePerPid,
    RaiseLimiter, RebroadcastGate, Steps,
};

#[derive(Default)]
struct Fake {
    log: Vec<&'static str>,
    fail_create: bool,
    panic_in_pump: bool,
    cancelled: bool,
}

impl Steps for Fake {
    fn create(&mut self) -> Result<(), String> {
        self.log.push("create");
        if self.fail_create {
            Err("no window".into())
        } else {
            Ok(())
        }
    }
    fn cancelled(&self) -> bool {
        self.cancelled
    }
    fn ready(&mut self) {
        self.log.push("ready");
    }
    fn raise(&mut self) {
        self.log.push("raise");
    }
    fn hook(&mut self) {
        self.log.push("hook");
    }
    fn broadcast(&mut self) {
        self.log.push("broadcast");
    }
    fn pump(&mut self) {
        self.log.push("pump");
        if self.panic_in_pump {
            panic!("the host thread panicked");
        }
    }
    fn unhook(&mut self) {
        self.log.push("unhook");
    }
    fn destroy(&mut self) {
        self.log.push("destroy");
    }
}

#[test]
fn a_host_creates_announces_raises_hooks_and_tells_the_apps_then_undoes_it_in_that_order() {
    let mut f = Fake::default();
    run_steps(&mut f).unwrap();
    // The UI and the guard know the window before the apps are told, the hook is in before the first broadcast (the apps'
    // re-adds are seen wherever they land), and it is out and the window gone before they are told again.
    assert_eq!(
        f.log,
        [
            "create",
            "ready",
            "raise",
            "hook",
            "broadcast",
            "pump",
            "unhook",
            "destroy",
            "broadcast"
        ]
    );
}

#[test]
fn a_host_that_could_not_make_its_window_broadcasts_nothing() {
    let mut f = Fake {
        fail_create: true,
        ..Fake::default()
    };
    assert_eq!(run_steps(&mut f), Err("no window".into()));
    assert_eq!(
        f.log,
        ["create"],
        "nothing was changed, so nothing is undone"
    );
}

#[test]
fn a_stop_asked_for_before_the_window_was_announced_destroys_it_and_tells_nobody() {
    let mut f = Fake {
        cancelled: true,
        ..Fake::default()
    };
    run_steps(&mut f).unwrap();
    assert_eq!(
        f.log,
        ["create", "destroy"],
        "the apps never heard of this host: nothing to take back"
    );
}

// The tests that panic need `panic = "unwind"`: the release profile aborts (`Cargo.toml`), where a panic in the host
// ends the process and the guard is the recovery (docs/shell-design.md 6.5). `cargo test` always unwinds.
#[cfg(panic = "unwind")]
#[test]
fn a_panic_in_the_loop_still_destroys_the_window_and_tells_the_apps_to_go_back_to_explorer() {
    let mut f = Fake {
        panic_in_pump: true,
        ..Fake::default()
    };
    let r = catch_unwind(AssertUnwindSafe(|| {
        let _ = run_steps(&mut f);
    }));
    assert!(r.is_err());
    assert_eq!(
        f.log,
        [
            "create",
            "ready",
            "raise",
            "hook",
            "broadcast",
            "pump",
            "unhook",
            "destroy",
            "broadcast"
        ]
    );
}

#[test]
fn the_window_is_raised_only_when_another_tray_window_comes_first() {
    assert!(!needs_raise(0x10, 0x10), "ours is first");
    assert!(needs_raise(0x20, 0x10), "explorer's is above");
    assert!(
        !needs_raise(0, 0x10),
        "no tray window found at all: nothing to fix"
    );
}

#[test]
fn a_fight_over_the_z_order_is_limited_and_a_quiet_period_allows_raising_again() {
    let mut l = RaiseLimiter::default();
    for i in 0..RaiseLimiter::MAX as u64 {
        assert!(l.allow(i), "{i}");
    }
    assert!(!l.allow(100), "too many in the window");
    assert!(!l.allow(RaiseLimiter::WINDOW_MS - 1));
    // The first raise left the window at 0 + 2000.
    assert!(l.allow(RaiseLimiter::WINDOW_MS), "the oldest ones aged out");
    let mut spaced = RaiseLimiter::default();
    for k in 0..100u64 {
        assert!(
            spaced.allow(k * 500),
            "a raise every half second is never limited"
        );
    }
}

#[test]
fn after_an_explorer_restart_the_apps_are_told_again_at_most_once_in_a_while() {
    let mut g = RebroadcastGate::default();
    assert!(g.allow(0), "the first restart is answered");
    assert!(!g.allow(1), "a second one right after is not");
    assert!(!g.allow(RebroadcastGate::MIN_GAP_MS - 1));
    assert!(g.allow(RebroadcastGate::MIN_GAP_MS), "a later restart is");
    assert!(
        !g.allow(RebroadcastGate::MIN_GAP_MS + 10),
        "the gap counts from the last broadcast, not the first"
    );
    // A program that answers every TaskbarCreated with its own cannot keep us broadcasting: a flood is one broadcast.
    let mut flood = RebroadcastGate::default();
    let made = (0..1000u64).filter(|t| flood.allow(*t)).count();
    assert_eq!(made, 1);
}

#[test]
fn the_reorder_hook_listens_to_explorer_and_never_to_every_process() {
    assert_eq!(explorer_hook_pid(4242), Some(4242));
    assert_eq!(
        explorer_hook_pid(0),
        None,
        "pid 0 would hook every process: no hook until explorer is found"
    );
}

#[test]
fn the_hook_follows_explorer_to_a_new_pid_and_waits_while_there_is_none() {
    assert!(needs_rehook(0, 4242), "first time explorer is found");
    assert!(
        needs_rehook(4242, 5000),
        "explorer restarted under a new pid"
    );
    assert!(!needs_rehook(4242, 4242), "same explorer: keep the hook");
    assert!(
        !needs_rehook(4242, 0),
        "explorer not found just now: no hook for pid 0, the old one stays"
    );
    assert!(!needs_rehook(0, 0));
}

#[test]
fn a_taskbar_created_is_a_restart_only_when_explorers_taskbar_is_a_new_one() {
    let seen = (0x5040a, 4242);
    assert!(
        !is_restart(seen, Some(seen)),
        "another program's TaskbarCreated: same window, same process"
    );
    assert!(
        is_restart(seen, Some((0x6050b, 5000))),
        "a new window under a new pid"
    );
    assert!(
        is_restart(seen, Some((0x5040a, 5000))),
        "the same handle value in a new process"
    );
    assert!(
        is_restart(seen, Some((0x6050b, 4242))),
        "a new window in the same process"
    );
    assert!(
        is_restart((0, 0), Some(seen)),
        "explorer was missing at the start and is here now"
    );
    assert!(
        !is_restart(seen, None),
        "no explorer taskbar to follow: nothing to do"
    );
    assert!(!is_restart((0, 0), None));
}

#[test]
fn an_adopted_icons_process_is_told_taskbar_created_once() {
    let mut told = OncePerPid::default();
    assert!(told.first(4242), "the first adopted icon of the process");
    assert!(!told.first(4242), "never twice in one start");
    assert!(told.first(4243), "another process has its own turn");
    assert!(!told.first(0), "a process we cannot name is not told");
    for pid in 1..OncePerPid::MAX as u32 {
        told.first(10_000 + pid);
    }
    assert!(
        !told.first(99_999),
        "bounded: past the limit nobody new is told"
    );
}

#[test]
fn only_the_desktops_reorders_and_every_foreground_change_arm_the_z_order_check() {
    assert!(arms_check(EVENT_OBJECT_REORDER, true));
    assert!(
        !arms_check(EVENT_OBJECT_REORDER, false),
        "a window's children reordered: not the top-level order"
    );
    assert!(arms_check(EVENT_SYSTEM_FOREGROUND, true));
    assert!(
        arms_check(EVENT_SYSTEM_FOREGROUND, false),
        "a click on the taskbar reports the taskbar, not the desktop"
    );
    assert!(!arms_check(0x8002, true), "any other event does nothing");
}

#[test]
fn the_broadcast_leaves_out_this_process_and_the_guard() {
    let skip = [10, 20];
    assert!(!broadcast_target(10, &skip) && !broadcast_target(20, &skip));
    assert!(broadcast_target(30, &skip) && broadcast_target(0, &skip));
    assert!(broadcast_target(7, &[]));
}

#[test]
fn a_retry_tells_only_the_processes_that_hold_no_icon_with_us() {
    let skip = [10];
    assert!(
        window_target(30, "Hidden", &skip, false),
        "may have added to explorer"
    );
    assert!(
        !window_target(30, "Hidden", &skip, true),
        "already with us: no churn"
    );
    assert!(
        !window_target(10, "Hidden", &skip, false),
        "still not ours or the guard's"
    );
}

#[test]
fn the_broadcast_leaves_out_explorers_taskbar_windows_and_no_other_window() {
    // The taskbar took the top of the z-order on the message: it gets none. The windows of the shell's own icons do.
    assert!(taskbar_class("Shell_TrayWnd") && taskbar_class("Shell_SecondaryTrayWnd"));
    assert!(!window_target(99, "Shell_TrayWnd", &[], false));
    assert!(!window_target(99, "Shell_SecondaryTrayWnd", &[], false));
    for class in [
        "SystemTray_Main",
        "BluetoothNotificationAreaIconWindowClass",
        "ATL:00007FF90151A050",
        "Chrome_WidgetWin_0",
    ] {
        assert!(window_target(99, class, &[10], false), "{class}");
    }
}
