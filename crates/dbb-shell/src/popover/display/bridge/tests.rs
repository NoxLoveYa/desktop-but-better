use super::*;

fn target(n: u32) -> TargetId {
    TargetId {
        adapter: (0, 0),
        id: n,
    }
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

#[test]
fn a_write_in_flight_and_three_seconds_after_it_ends_expect_display_changes() {
    let t0 = Instant::now();
    let mut busy = HdrBusy::default();
    assert!(!busy.expects_change(t0), "nothing sent");
    busy.start(target(1), t0);
    assert!(busy.in_flight(target(1), t0 + secs(10)));
    assert!(busy.expects_change(t0 + secs(10)), "still in flight");
    busy.finish(target(1), t0 + secs(2));
    assert!(!busy.in_flight(target(1), t0 + secs(2)));
    assert!(busy.expects_change(t0 + secs(2)), "the moment it ended");
    assert!(busy.expects_change(t0 + secs(2) + HDR_GRACE - Duration::from_millis(1)));
    assert!(!busy.expects_change(t0 + secs(2) + HDR_GRACE), "3 s after the report");
}

#[test]
fn a_write_the_worker_never_reports_is_given_up_after_the_limit() {
    let t0 = Instant::now();
    let mut busy = HdrBusy::default();
    busy.start(target(1), t0);
    assert!(busy.expects_change(t0 + HDR_IN_FLIGHT_MAX - Duration::from_millis(1)));
    assert!(!busy.expects_change(t0 + HDR_IN_FLIGHT_MAX));
    assert!(!busy.in_flight(target(1), t0 + HDR_IN_FLIGHT_MAX));
}

#[test]
fn each_display_has_its_own_write_and_a_new_one_replaces_the_old() {
    let t0 = Instant::now();
    let mut busy = HdrBusy::default();
    busy.start(target(1), t0);
    busy.start(target(2), t0);
    busy.finish(target(1), t0 + secs(1));
    assert!(!busy.in_flight(target(1), t0 + secs(1)));
    assert!(busy.in_flight(target(2), t0 + secs(1)));
    // The second display is still in flight long after the first ended.
    assert!(busy.expects_change(t0 + secs(20)));
    busy.start(target(1), t0 + secs(30));
    assert!(busy.in_flight(target(1), t0 + secs(30)), "restarted");
    // A report for another target changes nothing.
    busy.finish(target(9), t0 + secs(31));
    assert!(busy.in_flight(target(1), t0 + secs(31)));
}

#[test]
fn the_outcomes_the_app_forwards_become_what_the_popover_reads() {
    let t0 = Instant::now();
    let mut valid = Modes::default();
    valid.set(Topology::Extend, true);
    valid.set(Topology::Clone, true);
    assert_eq!(modes(), None);
    forward_at(&Outcome::Validated(valid), t0);
    assert_eq!(modes(), Some(valid));

    // A switch that failed is shown once; one that worked and a revert are the app's business.
    forward_at(
        &Outcome::Applied {
            mode: Topology::Extend,
            result: Ok(()),
        },
        t0,
    );
    forward_at(&Outcome::Reverted(Ok(())), t0);
    assert_eq!(take_news(), News::default());
    forward_at(
        &Outcome::Applied {
            mode: Topology::Clone,
            result: Err(Win32Error(1610)),
        },
        t0,
    );
    assert_eq!(
        take_news().mode_error,
        Some((Topology::Clone, Win32Error(1610)))
    );
    assert_eq!(take_news(), News::default(), "once");
}

#[test]
fn an_hdr_outcome_ends_the_write_and_a_failure_is_remembered_once() {
    let t0 = Instant::now();
    hdr_start(target(3), t0);
    assert!(hdr_in_flight(target(3), t0));
    assert!(hdr_expects_change(t0));
    forward_at(
        &Outcome::Hdr {
            target: target(3),
            on: true,
            result: Err(Win32Error(87)),
        },
        t0,
    );
    assert!(!hdr_in_flight(target(3), t0));
    assert!(hdr_expects_change(t0 + secs(1)), "within the grace");
    assert_eq!(take_news().hdr_failed, [target(3)]);
    assert!(take_news().hdr_failed.is_empty());
    // A write the worker could not even queue fails at once.
    hdr_start(target(4), t0);
    hdr_failed_now(target(4), t0);
    assert!(!hdr_in_flight(target(4), t0));
    assert_eq!(take_news().hdr_failed, [target(4)]);
}

#[test]
fn the_levels_read_are_kept_per_monitor_path_for_the_session() {
    assert_eq!(cached(r"\\?\DISPLAY#A"), None);
    remember(r"\\?\DISPLAY#A", 42);
    remember(r"\\?\DISPLAY#B", 7);
    remember(r"\\?\DISPLAY#A", 43);
    assert_eq!(cached(r"\\?\DISPLAY#A"), Some(43));
    assert_eq!(cached(r"\\?\DISPLAY#B"), Some(7));
}

#[test]
fn the_revert_pending_flag_and_the_app_configuration_are_plain_state() {
    assert!(!revert_pending());
    set_revert_pending(true);
    assert!(revert_pending());
    set_revert_pending(false);
    assert!(!revert_pending());
    assert!(notify().is_none() && panel().is_none());
    configure(Some(Arc::new(|| {})), Some(wmi::Shared::new()));
    assert!(notify().is_some() && panel().is_some());
    configure(None, None);
    assert!(notify().is_none() && panel().is_none());
}
