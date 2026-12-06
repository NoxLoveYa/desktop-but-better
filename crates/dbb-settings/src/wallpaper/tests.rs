use super::*;

#[test]
fn nothing_runs_off_the_page_and_the_request_waits_for_it() {
    let now = Instant::now();
    let mut w = Wanted::default();
    assert!(!w.start(true, now), "nothing was asked");
    w.request();
    assert!(!w.start(false, now), "the page is not shown");
    assert!(
        w.start(true, now),
        "the page opened: the waiting request runs"
    );
    assert!(!w.start(true, now), "and only once");
}

#[test]
fn one_snapshot_at_a_time_and_a_request_during_one_is_served_after() {
    let now = Instant::now();
    let mut w = Wanted::default();
    w.request();
    assert!(w.start(true, now));
    w.request();
    assert!(!w.start(true, now), "busy");
    w.finished();
    assert!(
        w.start(true, now),
        "the second request runs after the first answered"
    );
}

#[test]
fn a_burst_of_changes_gives_one_snapshot_after_it_settles() {
    let t0 = Instant::now();
    let mut w = Wanted::default();
    w.changed(t0);
    w.changed(t0 + Duration::from_millis(100));
    assert!(
        !w.start(true, t0 + Duration::from_millis(350)),
        "the last message was 250 ms ago"
    );
    assert_eq!(
        w.settle_at(),
        Some(t0 + Duration::from_millis(100) + SETTLE)
    );
    assert!(w.start(true, t0 + Duration::from_millis(100) + SETTLE));
    assert_eq!(w.settle_at(), None);
}

#[test]
fn a_change_off_the_page_is_kept_for_the_next_visit() {
    let t0 = Instant::now();
    let mut w = Wanted::default();
    w.changed(t0);
    assert!(!w.start(false, t0 + SETTLE));
    assert!(w.start(true, t0 + SETTLE));
}
