use super::*;

#[test]
fn the_service_runs_while_the_item_is_on_or_a_revert_is_pending() {
    assert!(service_wanted(true, false));
    assert!(service_wanted(true, true));
    assert!(
        service_wanted(false, true),
        "the setting turned off keeps the revert"
    );
    assert!(
        !service_wanted(false, false),
        "off and nothing pending: workers stop"
    );
}

#[test]
fn the_setting_does_not_touch_a_pending_change() {
    let mut p = Pending::new();
    p.request(Topology::Clone).unwrap();
    p.applied(
        Topology::Clone,
        true,
        Instant::now(),
        std::time::Duration::from_millis(u64::from(REVERT_MS)),
    );
    // `top_bar.display` goes off: the service stays for the revert, which still runs.
    assert!(service_wanted(false, p.busy()));
    assert!(p.revert());
    p.reverted();
    assert!(!service_wanted(false, p.busy()), "then it stops");
}

#[test]
fn the_snapshot_is_stale_once_after_a_display_change_or_a_colour_event() {
    take_snapshot_stale();
    assert!(
        !take_snapshot_stale(),
        "a brightness notification marks nothing"
    );
    mark_snapshot_stale();
    assert!(take_snapshot_stale());
    assert!(!take_snapshot_stale(), "once");
    // The colour event's notify marks it and posts (no app window in a test: the post fails quietly).
    colour_notify()();
    assert!(take_snapshot_stale());
    notify()();
    assert!(!take_snapshot_stale(), "the plain notify does not");
}

#[test]
fn a_mode_failure_is_taken_once() {
    take_mode_error();
    set_mode_error(ModeFailure::Revert, Win32Error(1610));
    assert_eq!(
        take_mode_error(),
        Some((ModeFailure::Revert, Win32Error(1610)))
    );
    assert_eq!(take_mode_error(), None);
    set_mode_error(ModeFailure::Switch(Topology::Extend), Win32Error(31));
    set_mode_error(ModeFailure::Revert, Win32Error(5));
    assert_eq!(
        take_mode_error(),
        Some((ModeFailure::Revert, Win32Error(5))),
        "the latest one"
    );
}

#[test]
fn a_new_confirmation_makes_the_old_ones_token_stale() {
    let first = next_confirm_token();
    assert_eq!(confirm_token(), first);
    let second = next_confirm_token();
    assert_ne!(first, second);
    assert_eq!(confirm_token(), second);
}

fn monitor(device: &str, left: i32, primary: bool) -> MonitorDesc {
    MonitorDesc {
        device: device.into(),
        handle: 1,
        rect: crate::bar::Rect {
            left,
            top: 0,
            right: left + 2560,
            bottom: 1440,
        },
        dpi: 96,
        refresh_hz: 60,
        primary,
    }
}

#[test]
fn the_confirmation_sits_on_the_primary_monitor() {
    let monitors = [
        monitor("\\\\.\\DISPLAY2", -2560, false),
        monitor("\\\\.\\DISPLAY1", 0, true),
    ];
    assert_eq!(confirm_point(&monitors), Some((1280, 720)));
    // No primary flag (a half-made list): the first monitor.
    let monitors = [monitor("\\\\.\\DISPLAY2", -2560, false)];
    assert_eq!(confirm_point(&monitors), Some((-1280, 720)));
    assert_eq!(confirm_point(&[]), None);
}

#[test]
fn the_quit_path_follows_the_outcomes_and_opens_nothing() {
    let t0 = Instant::now();
    let mut p = Pending::new();
    p.request(Topology::Clone).unwrap();
    settle(
        &mut p,
        &Outcome::Applied {
            mode: Topology::Clone,
            result: Ok(()),
        },
        t0,
    );
    assert_eq!(p.quit_step(), QuitStep::SendRevert);
    assert!(p.revert());
    settle(&mut p, &Outcome::Reverted(Ok(())), t0);
    assert_eq!(p.quit_step(), QuitStep::Done);
}

#[test]
fn a_failed_apply_during_quit_leaves_nothing_to_revert() {
    let mut p = Pending::new();
    p.request(Topology::External).unwrap();
    settle(
        &mut p,
        &Outcome::Applied {
            mode: Topology::External,
            result: Err(Win32Error(1610)),
        },
        Instant::now(),
    );
    assert_eq!(p.quit_step(), QuitStep::Done);
}

#[test]
fn a_revert_that_failed_still_ends_the_wait() {
    let t0 = Instant::now();
    let mut p = Pending::new();
    p.request(Topology::Internal).unwrap();
    p.applied(
        Topology::Internal,
        true,
        t0,
        std::time::Duration::from_secs(15),
    );
    assert!(p.revert());
    settle(&mut p, &Outcome::Reverted(Err(Win32Error(87))), t0);
    assert_eq!(p.quit_step(), QuitStep::Done);
}

#[test]
fn the_two_requests_carry_their_anchor_and_pin_ids() {
    use crate::popover::Request;
    let a = crate::popup::Anchor::Point { x: 4, y: 5 };
    assert_eq!(Request::Display { anchor: a }.anchor(), a);
    assert_eq!(Request::Display { anchor: a }.id(), "display");
    assert_eq!(Request::DisplayConfirm { anchor: a }.anchor(), a);
    assert_eq!(Request::DisplayConfirm { anchor: a }.id(), CONFIRM_ID);
    assert_ne!(CONFIRM_ID, "display", "the question is a widget of its own");
    assert!(crate::app::DevPopover::parse("display").is_some());
}

#[test]
fn the_revert_lasts_fifteen_seconds() {
    assert_eq!(REVERT_MS, 15_000);
}
