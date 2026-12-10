use super::*;

const WAIT: Duration = Duration::from_secs(15);

/// A change that was applied and waits for its answer, with the clock at `t0`.
fn waiting(mode: Topology, t0: Instant) -> Pending {
    let mut p = Pending::new();
    assert_eq!(p.request(mode), Ok(()));
    assert_eq!(
        p.applied(mode, true, t0, WAIT),
        Applied::Confirm {
            deadline: t0 + WAIT
        }
    );
    p
}

#[test]
fn a_request_applies_then_waits_for_the_answer() {
    let t0 = Instant::now();
    let mut p = Pending::new();
    assert!(!p.busy());
    assert_eq!(p.request(Topology::Clone), Ok(()));
    assert_eq!(p.stage(), Stage::Applying(Topology::Clone));
    assert!(p.busy());
    assert_eq!(p.deadline(), None, "no deadline before the mode is on");
    assert_eq!(
        p.applied(Topology::Clone, true, t0, WAIT),
        Applied::Confirm {
            deadline: t0 + WAIT
        }
    );
    assert_eq!(p.deadline(), Some(t0 + WAIT));
}

#[test]
fn keep_ends_the_change() {
    let t0 = Instant::now();
    let mut p = waiting(Topology::Extend, t0);
    assert!(p.keep());
    assert_eq!(p.stage(), Stage::Idle);
    assert_eq!(p.deadline(), None);
    assert!(!p.keep(), "kept already");
    assert!(!p.revert(), "nothing left to revert");
}

#[test]
fn revert_goes_through_the_worker_and_ends_with_its_outcome() {
    let mut p = waiting(Topology::Internal, Instant::now());
    assert!(p.revert());
    assert_eq!(p.stage(), Stage::Reverting);
    assert!(p.busy(), "the next change waits for the revert");
    assert!(!p.revert(), "one Job::Revert only");
    p.reverted();
    assert_eq!(p.stage(), Stage::Idle);
}

#[test]
fn the_timer_reverts_at_the_deadline() {
    let t0 = Instant::now();
    let mut p = waiting(Topology::External, t0);
    assert!(p.timeout(t0 + WAIT));
    assert_eq!(p.stage(), Stage::Reverting);
    assert!(!p.timeout(t0 + WAIT), "a second timer message does nothing");
}

#[test]
fn a_timer_message_a_little_early_still_counts() {
    let t0 = Instant::now();
    let mut p = waiting(Topology::External, t0);
    assert!(p.timeout(t0 + WAIT - Duration::from_millis(50)));
}

#[test]
fn a_stale_timer_message_of_an_answered_change_does_nothing() {
    let t0 = Instant::now();
    let mut p = waiting(Topology::Clone, t0);
    assert!(p.keep());
    // The killed timer's message was already queued; a new change started meanwhile.
    let t1 = t0 + Duration::from_secs(2);
    assert_eq!(p.request(Topology::Extend), Ok(()));
    p.applied(Topology::Extend, true, t1, WAIT);
    assert!(!p.timeout(t0 + WAIT), "the new change has its own 15 s");
    assert_eq!(
        p.stage(),
        Stage::Pending {
            mode: Topology::Extend,
            deadline: t1 + WAIT
        }
    );
    assert!(p.timeout(t1 + WAIT));
}

#[test]
fn a_second_request_while_one_is_in_progress_is_refused() {
    let t0 = Instant::now();
    let mut p = Pending::new();
    assert_eq!(p.request(Topology::Clone), Ok(()));
    assert_eq!(p.request(Topology::Extend), Err(Refused::Busy), "applying");
    p.applied(Topology::Clone, true, t0, WAIT);
    assert_eq!(p.request(Topology::Extend), Err(Refused::Busy), "pending");
    assert!(p.revert());
    assert_eq!(p.request(Topology::Extend), Err(Refused::Busy), "reverting");
    p.reverted();
    assert_eq!(p.request(Topology::Extend), Ok(()), "idle again");
}

#[test]
fn an_error_from_windows_asks_nothing_and_frees_the_state() {
    let mut p = Pending::new();
    p.request(Topology::Internal).unwrap();
    assert_eq!(
        p.applied(Topology::Internal, false, Instant::now(), WAIT),
        Applied::Failed
    );
    assert_eq!(p.stage(), Stage::Idle);
    assert!(!p.revert(), "nothing was changed, nothing is reverted");
}

#[test]
fn an_outcome_nobody_asked_for_is_ignored() {
    let t0 = Instant::now();
    let mut p = Pending::new();
    assert_eq!(
        p.applied(Topology::Clone, true, t0, WAIT),
        Applied::Ignored,
        "idle"
    );
    p.request(Topology::Extend).unwrap();
    assert_eq!(
        p.applied(Topology::Clone, true, t0, WAIT),
        Applied::Ignored,
        "another mode"
    );
    assert_eq!(p.stage(), Stage::Applying(Topology::Extend));
}

#[test]
fn a_request_the_worker_could_not_take_frees_the_state() {
    let mut p = Pending::new();
    p.request(Topology::Clone).unwrap();
    p.not_sent();
    assert_eq!(p.stage(), Stage::Idle);
    // Not after the mode was applied: that revert still runs.
    let mut p = waiting(Topology::Clone, Instant::now());
    p.not_sent();
    assert!(p.busy());
}

#[test]
fn quit_reverts_a_pending_change_first() {
    let t0 = Instant::now();
    let mut p = Pending::new();
    assert_eq!(p.quit_step(), QuitStep::Done);
    p.request(Topology::Clone).unwrap();
    assert_eq!(
        p.quit_step(),
        QuitStep::Wait,
        "the outcome of the apply is awaited"
    );
    p.applied(Topology::Clone, true, t0, WAIT);
    assert_eq!(p.quit_step(), QuitStep::SendRevert);
    assert!(p.revert());
    assert_eq!(p.quit_step(), QuitStep::Wait, "the outcome of the revert");
    p.reverted();
    assert_eq!(p.quit_step(), QuitStep::Done);
}

#[test]
fn quit_during_an_apply_that_fails_has_nothing_to_revert() {
    let mut p = Pending::new();
    p.request(Topology::Internal).unwrap();
    p.applied(Topology::Internal, false, Instant::now(), WAIT);
    assert_eq!(p.quit_step(), QuitStep::Done);
}
