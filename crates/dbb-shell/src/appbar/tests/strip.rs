use super::*;

#[test]
fn the_work_area_loses_the_strip_when_the_call_reserved() {
    let top = r(0, 0, 2560, 37);
    assert!(strip_reserved(Edge::Top, top, r(0, 37, 2560, 1392)));
    assert!(
        strip_reserved(Edge::Top, top, r(0, 85, 2560, 1392)),
        "another bar below it"
    );
    assert!(
        !strip_reserved(Edge::Top, top, r(0, 0, 2560, 1392)),
        "the work area starts at the monitor's top"
    );
    let dock = r(0, 1355, 2560, 1440);
    assert!(strip_reserved(Edge::Bottom, dock, r(0, 0, 2560, 1355)));
    assert!(!strip_reserved(Edge::Bottom, dock, r(0, 0, 2560, 1440)));
}

#[test]
fn the_work_area_check_is_armed_once_and_taken_once() {
    let mut check = WorkAreaCheck::new();
    assert_eq!(check.take(), None, "nothing armed, nothing to read");
    let first = r(0, 0, 2560, 28);
    assert!(
        check.arm(Edge::Top, first),
        "the first direct SETPOS starts the timer"
    );
    assert!(
        !check.arm(Edge::Bottom, r(0, 1355, 2560, 1440)),
        "a later SETPOS does not arm it again"
    );
    assert_eq!(
        check.take(),
        Some((Edge::Top, first)),
        "the timer reads the first strip"
    );
    assert_eq!(check.take(), None, "the check runs once");
    assert!(
        !check.arm(Edge::Top, first),
        "and is never armed again after it ran"
    );
}

#[test]
fn s1b_rects_at_100_percent_with_the_taskbar_visible() {
    // QUERYPOS answers (0,0,2560,1392) for the monitor rectangle (the 48 px taskbar is cut off the bottom).
    let q = r(0, 0, 2560, 1392);
    assert_eq!(cut(Edge::Top, q, 37), r(0, 0, 2560, 37));
    assert_eq!(cut(Edge::Bottom, q, 85), r(0, 1307, 2560, 1392));
}

#[test]
fn the_guard_hides_the_taskbar_so_the_dock_strip_starts_at_the_monitor_edge() {
    let q = r(0, 0, 2560, 1440);
    assert_eq!(cut(Edge::Bottom, q, 85), r(0, 1355, 2560, 1440));
}

#[test]
fn the_secondary_monitor_keeps_its_negative_x() {
    let q = r(-2560, 0, 0, 1392);
    assert_eq!(cut(Edge::Top, q, 37), r(-2560, 0, 0, 37));
    assert_eq!(cut(Edge::Bottom, q, 85), r(-2560, 1307, 0, 1392));
}

#[test]
fn a_thickness_larger_than_the_answer_is_clamped() {
    assert_eq!(cut(Edge::Top, r(0, 0, 100, 20), 50), r(0, 0, 100, 20));
    assert_eq!(cut(Edge::Bottom, r(0, 0, 100, 20), -5), r(0, 20, 100, 20));
}

#[test]
fn setpos_only_when_the_strip_changed() {
    let s = r(0, 1307, 2560, 1392);
    assert!(needs_setpos(None, s));
    assert!(!needs_setpos(Some(s), s));
    assert!(needs_setpos(Some(s), r(0, 1308, 2560, 1392)));
}

#[test]
fn a_setpos_that_did_not_reach_explorer_is_not_committed_and_is_sent_again() {
    let s = r(0, 0, 2560, 37);
    // Delivered: explorer answers TRUE.
    assert_eq!(committed_after(None, s, 1), Some(s));
    // Not delivered (0): still nothing committed, so the next layout needs SETPOS again.
    let after = committed_after(None, s, 0);
    assert_eq!(after, None);
    assert!(needs_setpos(after, s));
    // A failed move keeps the older strip (which is what explorer holds), and the new one is still due.
    let old = r(0, 0, 2560, 30);
    let kept = committed_after(Some(old), s, 0);
    assert_eq!(kept, Some(old));
    assert!(needs_setpos(kept, s));
}

#[test]
fn moving_the_dock_to_another_monitor_changes_the_strip_and_only_the_strip() {
    // The dock moves from DISPLAY1 (0..2560) to DISPLAY2 (-2560..0): same registration, new QUERYPOS rect.
    let on_1 = cut(Edge::Bottom, r(0, 0, 2560, 1392), 85);
    let on_2 = cut(Edge::Bottom, r(-2560, 0, 0, 1392), 85);
    assert!(needs_setpos(Some(on_1), on_2));
    assert_eq!((on_2.top, on_2.bottom), (on_1.top, on_1.bottom));
    // A top bar next to it is untouched: its strip does not depend on the bottom edge.
    assert_eq!(
        cut(Edge::Top, r(0, 0, 2560, 1392), 37),
        cut(Edge::Top, r(0, 0, 2560, 1440), 37)
    );
}
