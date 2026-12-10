use super::*;

fn saved(old: Option<Topology>) -> Saved {
    Saved {
        paths: Vec::new(),
        modes: Vec::new(),
        old,
    }
}

/// Records the calls and answers from the lists.
#[derive(Default)]
struct Fake {
    calls: Vec<String>,
    apply_fails: bool,
    revert_fails: bool,
    hdr_fails: bool,
    /// A panel was found (`Watch(true)` starts its query only then).
    has_panel: bool,
    watching: bool,
    /// The fake clock; `None` reads the real one. A mode set moves it on by `apply_takes`.
    clock: Option<Instant>,
    apply_takes: Duration,
}

impl Ccd for Fake {
    fn validate_all(&mut self) -> Modes {
        self.calls.push("validate".into());
        Modes {
            extend: true,
            clone: true,
            ..Modes::default()
        }
    }
    fn apply(&mut self, mode: Topology) -> Result<Saved, Win32Error> {
        self.calls.push(format!("apply {mode:?}"));
        if let Some(clock) = &mut self.clock {
            *clock += self.apply_takes;
        }
        if self.apply_fails {
            Err(Win32Error(1610))
        } else {
            Ok(saved(Some(Topology::Extend)))
        }
    }
    fn revert(&mut self, saved: &Saved) -> Result<(), Win32Error> {
        self.calls.push(format!("revert to {:?}", saved.old));
        if self.revert_fails {
            Err(Win32Error(87))
        } else {
            Ok(())
        }
    }
    fn hdr_write(&mut self, target: TargetId, on: bool) -> Result<(), Win32Error> {
        self.calls.push(format!("hdr {} {on}", target.id));
        if self.hdr_fails {
            Err(Win32Error(5))
        } else {
            Ok(())
        }
    }
    fn panel(&mut self, job: Job) -> bool {
        self.calls.push(format!("panel {job:?}"));
        if let Job::Watch(on) = job {
            self.watching = on && self.has_panel;
        }
        self.watching
    }
    fn now(&mut self) -> Instant {
        self.clock.unwrap_or_else(Instant::now)
    }
}

fn target() -> TargetId {
    TargetId {
        adapter: (1, 0),
        id: 4352,
    }
}

#[test]
fn validate_reports_the_modes() {
    let (mut core, mut fake) = (Core::default(), Fake::default());
    let out = core.handle(Job::Validate, &mut fake);
    let Some(Outcome::Validated(modes)) = out else {
        panic!("{out:?}");
    };
    assert_eq!(modes.count(), 2);
    assert!(!core.holds_saved());
}

#[test]
fn an_applied_mode_keeps_the_configuration_for_the_revert() {
    let (mut core, mut fake) = (Core::default(), Fake::default());
    let out = core.handle(Job::Topology(Topology::Internal), &mut fake);
    assert_eq!(
        out,
        Some(Outcome::Applied {
            mode: Topology::Internal,
            result: Ok(())
        })
    );
    assert!(core.holds_saved());
    let out = core.handle(Job::Revert, &mut fake);
    assert_eq!(out, Some(Outcome::Reverted(Ok(()))));
    assert!(!core.holds_saved());
    assert_eq!(fake.calls, ["apply Internal", "revert to Some(Extend)"]);
}

#[test]
fn a_failed_apply_saves_nothing() {
    let mut core = Core::default();
    let mut fake = Fake {
        apply_fails: true,
        ..Fake::default()
    };
    let out = core.handle(Job::Topology(Topology::Clone), &mut fake);
    assert_eq!(
        out,
        Some(Outcome::Applied {
            mode: Topology::Clone,
            result: Err(Win32Error(1610))
        })
    );
    assert!(!core.holds_saved());
}

#[test]
fn a_failed_apply_keeps_an_earlier_configuration() {
    let mut core = Core::default();
    let mut fake = Fake::default();
    core.handle(Job::Topology(Topology::Clone), &mut fake);
    fake.apply_fails = true;
    core.handle(Job::Topology(Topology::External), &mut fake);
    assert!(core.holds_saved());
}

#[test]
fn a_revert_without_a_saved_configuration_is_an_error_and_calls_nothing() {
    let (mut core, mut fake) = (Core::default(), Fake::default());
    let out = core.handle(Job::Revert, &mut fake);
    assert_eq!(
        out,
        Some(Outcome::Reverted(Err(Win32Error(ERROR_NOT_FOUND.0))))
    );
    assert!(fake.calls.is_empty());
}

#[test]
fn a_revert_that_fails_still_drops_the_configuration() {
    let mut core = Core::default();
    let mut fake = Fake {
        revert_fails: true,
        ..Fake::default()
    };
    core.handle(Job::Topology(Topology::Clone), &mut fake);
    let out = core.handle(Job::Revert, &mut fake);
    assert_eq!(out, Some(Outcome::Reverted(Err(Win32Error(87)))));
    // Nothing else is tried: a second revert finds nothing.
    let out = core.handle(Job::Revert, &mut fake);
    assert_eq!(
        out,
        Some(Outcome::Reverted(Err(Win32Error(ERROR_NOT_FOUND.0))))
    );
}

#[test]
fn hdr_jobs_report_their_result() {
    let mut core = Core::default();
    let mut fake = Fake::default();
    let job = Job::Hdr {
        target: target(),
        on: true,
    };
    assert_eq!(
        core.handle(job, &mut fake),
        Some(Outcome::Hdr {
            target: target(),
            on: true,
            result: Ok(())
        })
    );
    fake.hdr_fails = true;
    assert_eq!(
        core.handle(job, &mut fake),
        Some(Outcome::Hdr {
            target: target(),
            on: true,
            result: Err(Win32Error(5))
        })
    );
    // An HDR write never touches the saved topology.
    assert!(!core.holds_saved());
}

#[test]
fn panel_jobs_go_to_the_panel_and_publish_no_outcome() {
    let (mut core, mut fake) = (Core::default(), Fake::default());
    for job in [Job::Read, Job::Write, Job::Watch(true), Job::Watch(false)] {
        assert_eq!(core.handle(job, &mut fake), None);
    }
    assert_eq!(
        fake.calls,
        [
            "panel Read",
            "panel Write",
            "panel Watch(true)",
            "panel Watch(false)"
        ]
    );
    assert!(!core.holds_saved());
}

#[test]
fn stop_is_not_a_job_of_the_core() {
    let (mut core, mut fake) = (Core::default(), Fake::default());
    assert_eq!(core.handle(Job::Stop, &mut fake), None);
    assert!(fake.calls.is_empty());
}

#[test]
fn a_watched_panel_keeps_the_worker_until_the_popover_closes() {
    let mut core = Core::default();
    let mut fake = Fake {
        has_panel: true,
        ..Fake::default()
    };
    let t0 = Instant::now();
    assert!(!core.busy());
    core.handle(Job::Watch(true), &mut fake);
    assert!(core.busy());
    assert_eq!(core.wait(t0), WATCHING);
    // The popover closed: the idle time runs again.
    core.handle(Job::Watch(false), &mut fake);
    assert!(!core.busy());
    assert_eq!(core.wait(t0), IDLE);
}

#[test]
fn a_watch_without_a_panel_does_not_hold_the_worker() {
    let (mut core, mut fake) = (Core::default(), Fake::default());
    core.handle(Job::Watch(true), &mut fake);
    assert!(!core.busy());
}

#[test]
fn a_saved_configuration_wins_over_the_watch_in_the_wait() {
    let mut core = Core::default();
    let mut fake = Fake {
        has_panel: true,
        ..Fake::default()
    };
    let t0 = Instant::now();
    fake.clock = Some(t0);
    core.handle(Job::Watch(true), &mut fake);
    core.handle(Job::Topology(Topology::Clone), &mut fake);
    assert_eq!(core.wait(t0), SAVED_KEPT);
}

#[test]
fn the_saved_configuration_outlives_the_idle_time_and_then_expires() {
    let mut core = Core::default();
    let t0 = Instant::now();
    let mut fake = Fake {
        clock: Some(t0),
        ..Fake::default()
    };
    assert_eq!(core.wait(t0), IDLE);
    core.handle(Job::Topology(Topology::Clone), &mut fake);
    // Held: the worker waits for the expiry, not for the idle time.
    assert_eq!(core.wait(t0), SAVED_KEPT);
    assert_eq!(
        core.wait(t0 + SAVED_KEPT - Duration::from_secs(5)),
        Duration::from_secs(5)
    );
    core.expire(t0 + SAVED_KEPT - Duration::from_secs(1));
    assert!(core.holds_saved());
    core.expire(t0 + SAVED_KEPT);
    assert!(!core.holds_saved());
    assert_eq!(core.wait(t0 + SAVED_KEPT), IDLE);
}

#[test]
fn a_slow_mode_set_does_not_cost_the_saved_configuration_its_time() {
    // The mode set takes 7 s; the app's 15 s timer starts when it is over. Counted from before the call, the 60 s limit
    // would be 53 s from the outcome; counted from after, it is the full 60.
    let mut core = Core::default();
    let t0 = Instant::now();
    let mut fake = Fake {
        clock: Some(t0),
        apply_takes: Duration::from_secs(7),
        ..Fake::default()
    };
    core.handle(Job::Topology(Topology::Extend), &mut fake);
    let applied = t0 + Duration::from_secs(7);
    assert_eq!(core.wait(applied), SAVED_KEPT);
    // The timer ran out 15 s after `Applied`: the configuration is still there for the revert.
    core.expire(applied + Duration::from_secs(15));
    assert!(core.holds_saved());
    let out = core.handle(Job::Revert, &mut fake);
    assert_eq!(out, Some(Outcome::Reverted(Ok(()))));
    assert_eq!(fake.calls, ["apply Extend", "revert to Some(Extend)"]);
    assert!(!core.holds_saved());
}

#[test]
fn the_limit_counts_from_the_end_of_the_mode_set() {
    let mut core = Core::default();
    let t0 = Instant::now();
    let mut fake = Fake {
        clock: Some(t0),
        apply_takes: Duration::from_secs(30),
        ..Fake::default()
    };
    core.handle(Job::Topology(Topology::Clone), &mut fake);
    // 59 s after the call began is 29 s after it ended.
    core.expire(t0 + SAVED_KEPT - Duration::from_secs(1));
    assert!(core.holds_saved());
    core.expire(t0 + Duration::from_secs(30) + SAVED_KEPT);
    assert!(!core.holds_saved());
}

#[test]
fn keep_drops_the_configuration_and_a_later_revert_finds_nothing() {
    let (mut core, mut fake) = (Core::default(), Fake::default());
    core.handle(Job::Topology(Topology::Internal), &mut fake);
    assert!(core.holds_saved());
    assert_eq!(core.handle(Job::Keep, &mut fake), None, "no outcome");
    assert!(!core.holds_saved());
    assert!(!core.busy());
    assert_eq!(
        core.handle(Job::Revert, &mut fake),
        Some(Outcome::Reverted(Err(Win32Error(ERROR_NOT_FOUND.0))))
    );
    assert_eq!(fake.calls, ["apply Internal"], "nothing was reverted");
}

#[test]
fn keep_without_a_saved_configuration_does_nothing() {
    let (mut core, mut fake) = (Core::default(), Fake::default());
    assert_eq!(core.handle(Job::Keep, &mut fake), None);
    assert!(fake.calls.is_empty());
}
