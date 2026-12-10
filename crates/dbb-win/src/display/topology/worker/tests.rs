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
    let out = core.handle(Job::Validate, &mut fake, Instant::now());
    let Some(Outcome::Validated(modes)) = out else {
        panic!("{out:?}");
    };
    assert_eq!(modes.count(), 2);
    assert!(!core.holds_saved());
}

#[test]
fn an_applied_mode_keeps_the_configuration_for_the_revert() {
    let (mut core, mut fake) = (Core::default(), Fake::default());
    let now = Instant::now();
    let out = core.handle(Job::Topology(Topology::Internal), &mut fake, now);
    assert_eq!(
        out,
        Some(Outcome::Applied {
            mode: Topology::Internal,
            result: Ok(())
        })
    );
    assert!(core.holds_saved());
    let out = core.handle(Job::Revert, &mut fake, now);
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
    let out = core.handle(Job::Topology(Topology::Clone), &mut fake, Instant::now());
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
    let now = Instant::now();
    let mut fake = Fake::default();
    core.handle(Job::Topology(Topology::Clone), &mut fake, now);
    fake.apply_fails = true;
    core.handle(Job::Topology(Topology::External), &mut fake, now);
    assert!(core.holds_saved());
}

#[test]
fn a_revert_without_a_saved_configuration_is_an_error_and_calls_nothing() {
    let (mut core, mut fake) = (Core::default(), Fake::default());
    let out = core.handle(Job::Revert, &mut fake, Instant::now());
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
    let now = Instant::now();
    core.handle(Job::Topology(Topology::Clone), &mut fake, now);
    let out = core.handle(Job::Revert, &mut fake, now);
    assert_eq!(out, Some(Outcome::Reverted(Err(Win32Error(87)))));
    // Nothing else is tried: a second revert finds nothing.
    let out = core.handle(Job::Revert, &mut fake, now);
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
        core.handle(job, &mut fake, Instant::now()),
        Some(Outcome::Hdr {
            target: target(),
            on: true,
            result: Ok(())
        })
    );
    fake.hdr_fails = true;
    assert_eq!(
        core.handle(job, &mut fake, Instant::now()),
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
fn jobs_of_other_workers_are_not_handled() {
    let (mut core, mut fake) = (Core::default(), Fake::default());
    for job in [Job::Read, Job::Write, Job::Watch(true), Job::Stop] {
        assert_eq!(core.handle(job, &mut fake, Instant::now()), None);
    }
    assert!(fake.calls.is_empty());
}

#[test]
fn the_saved_configuration_outlives_the_idle_time_and_then_expires() {
    let mut core = Core::default();
    let mut fake = Fake::default();
    let t0 = Instant::now();
    assert_eq!(core.wait(t0), IDLE);
    core.handle(Job::Topology(Topology::Clone), &mut fake, t0);
    // Held: the worker waits for the expiry, not for the idle time.
    assert_eq!(core.wait(t0), SAVED_KEPT);
    assert_eq!(
        core.wait(t0 + Duration::from_secs(15)),
        Duration::from_secs(5)
    );
    core.expire(t0 + Duration::from_secs(19));
    assert!(core.holds_saved());
    core.expire(t0 + SAVED_KEPT);
    assert!(!core.holds_saved());
    assert_eq!(core.wait(t0 + SAVED_KEPT), IDLE);
    assert_eq!(core.wait(t0 + Duration::from_secs(60)), IDLE);
}

#[test]
fn a_saved_configuration_outlasts_the_apps_revert_timer() {
    // The app's deadline is 15 s; the worker must still hold the configuration then.
    assert!(SAVED_KEPT > Duration::from_secs(15));
}
