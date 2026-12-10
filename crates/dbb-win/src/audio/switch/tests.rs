use super::*;

fn pending(id: &str) -> SwitchStatus {
    SwitchStatus::Pending { id: id.into() }
}

fn failed(id: &str, hr: i32) -> SwitchStatus {
    SwitchStatus::Failed { id: id.into(), hr }
}

#[test]
fn a_new_tracker_is_idle_and_waits_for_nothing() {
    let t = Tracker::new(true);
    assert_eq!(t.status(), &SwitchStatus::Idle);
    assert!(t.can_switch());
    assert_eq!(t.wait(Instant::now()), None);
    assert!(!Tracker::new(false).can_switch());
}

#[test]
fn pending_becomes_idle_on_the_matching_event() {
    let mut t = Tracker::new(true);
    let now = Instant::now();
    t.begin("B", now);
    assert_eq!(t.status(), &pending("B"));
    assert!(t.default_changed("B"));
    assert_eq!(t.status(), &SwitchStatus::Idle);
    assert_eq!(t.wait(now), None, "no timer once it is done");
    assert_eq!(t.expire(now + TIMEOUT * 2), None);
    assert!(t.can_switch());
}

#[test]
fn an_event_for_another_device_leaves_it_pending() {
    let mut t = Tracker::new(true);
    let now = Instant::now();
    t.begin("B", now);
    assert!(!t.default_changed("A"));
    assert_eq!(t.status(), &pending("B"));
    assert!(t.wait(now).is_some());
}

#[test]
fn an_event_without_a_switch_changes_nothing() {
    let mut t = Tracker::new(true);
    assert!(!t.default_changed("A"));
    assert_eq!(t.status(), &SwitchStatus::Idle);
}

#[test]
fn the_wait_runs_down_to_the_deadline_and_stops_there() {
    let mut t = Tracker::new(true);
    let now = Instant::now();
    t.begin("B", now);
    assert_eq!(t.wait(now), Some(TIMEOUT));
    assert_eq!(
        t.wait(now + Duration::from_millis(500)),
        Some(Duration::from_millis(1000))
    );
    assert_eq!(t.wait(now + TIMEOUT * 2), Some(Duration::ZERO));
}

#[test]
fn pending_fails_on_the_timeout() {
    let mut t = Tracker::new(true);
    let now = Instant::now();
    t.begin("B", now);
    assert_eq!(t.expire(now + Duration::from_millis(1499)), None, "not yet");
    assert_eq!(t.status(), &pending("B"));
    assert_eq!(t.expire(now + TIMEOUT), Some(false));
    assert_eq!(t.status(), &failed("B", HR_TIMEOUT));
    assert!(t.can_switch(), "one failure keeps switching on");
    assert_eq!(t.wait(now + TIMEOUT), None);
    assert_eq!(
        t.expire(now + TIMEOUT * 3),
        None,
        "a failure expires only once"
    );
}

#[test]
fn pending_fails_on_an_hresult() {
    let mut t = Tracker::new(true);
    assert!(!t.fail("B", 0x8000_4005_u32 as i32));
    assert_eq!(t.status(), &failed("B", 0x8000_4005_u32 as i32));
    assert!(t.can_switch());
}

#[test]
fn the_second_failure_turns_switching_off() {
    let mut t = Tracker::new(true);
    let now = Instant::now();
    assert!(!t.fail("B", HR_GONE));
    assert!(t.can_switch());
    t.begin("C", now);
    assert_eq!(
        t.expire(now + TIMEOUT),
        Some(true),
        "the timeout was the second failure"
    );
    assert!(!t.can_switch());
    assert_eq!(t.status(), &failed("C", HR_TIMEOUT));
    // A third failure does not report "turned off" again.
    assert!(!t.fail("D", HR_GONE));
    assert!(!t.can_switch());
}

#[test]
fn a_shown_failure_goes_when_the_default_moves() {
    let mut t = Tracker::new(true);
    t.fail("B", HR_GONE);
    assert!(t.default_changed("C"));
    assert_eq!(t.status(), &SwitchStatus::Idle);
    assert!(t.can_switch(), "the failure still counts");
    assert!(t.fail("D", HR_GONE), "the earlier failure is not forgotten");
    assert!(!t.can_switch());
}

#[test]
fn a_new_switch_replaces_a_pending_one() {
    let mut t = Tracker::new(true);
    let now = Instant::now();
    t.begin("B", now);
    t.begin("C", now + Duration::from_millis(100));
    assert_eq!(t.status(), &pending("C"));
    assert!(!t.default_changed("B"));
    assert!(t.default_changed("C"));
}
