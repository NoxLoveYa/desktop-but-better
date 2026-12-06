#[cfg(panic = "unwind")]
use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::tray::host::steps::{
    broadcast_target, needs_raise, run_steps, RaiseLimiter, RebroadcastGate, Steps,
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
    fn broadcast(&mut self) {
        self.log.push("broadcast");
    }
    fn pump(&mut self) {
        self.log.push("pump");
        if self.panic_in_pump {
            panic!("the host thread panicked");
        }
    }
    fn destroy(&mut self) {
        self.log.push("destroy");
    }
}

#[test]
fn a_host_creates_announces_raises_and_tells_the_apps_then_undoes_it_in_that_order() {
    let mut f = Fake::default();
    run_steps(&mut f).unwrap();
    // The UI and the guard know the window before the apps are told, and it is gone before they are told again.
    assert_eq!(
        f.log,
        [
            "create",
            "ready",
            "raise",
            "broadcast",
            "pump",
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
            "broadcast",
            "pump",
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
fn the_broadcast_leaves_out_this_process_and_the_guard() {
    let skip = [10, 20];
    assert!(!broadcast_target(10, &skip) && !broadcast_target(20, &skip));
    assert!(broadcast_target(30, &skip) && broadcast_target(0, &skip));
    assert!(broadcast_target(7, &[]));
}
