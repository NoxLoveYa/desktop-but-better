use super::*;

#[test]
fn start_not_in_front_opens_the_menu_at_once() {
    let mut g = Gate::default();
    assert_eq!(g.request(1, false), Act::Open(1));
    assert!(!g.waiting());
}

#[test]
fn start_in_front_closes_it_first_and_opens_when_the_foreground_leaves_start() {
    let mut g = Gate::default();
    assert_eq!(g.request(1, true), Act::CloseAndWait);
    assert!(g.waiting());
    // Foreground events while Start is still in front change nothing.
    assert_eq!(g.foreground(true), None);
    assert!(g.waiting());
    assert_eq!(g.foreground(false), Some(1));
    assert!(!g.waiting());
    // The timer after that has nothing left to open.
    assert_eq!(g.timeout(), None);
}

#[test]
fn the_timer_opens_the_menu_when_start_never_leaves_and_once_only() {
    let mut g = Gate::default();
    assert_eq!(g.request(7, true), Act::CloseAndWait);
    assert_eq!(g.timeout(), Some(7));
    assert_eq!(g.timeout(), None);
    assert_eq!(
        g.foreground(false),
        None,
        "the foreground event after the timeout does not open it twice"
    );
}

#[test]
fn a_second_right_click_while_waiting_replaces_the_request_and_never_posts_a_second_close() {
    let mut g = Gate::default();
    assert_eq!(g.request(1, true), Act::CloseAndWait);
    assert_eq!(g.request(2, true), Act::Wait);
    assert_eq!(g.foreground(false), Some(2));
}

#[test]
fn a_request_after_start_left_replaces_one_that_still_waited() {
    let mut g = Gate::default();
    assert_eq!(g.request(1, true), Act::CloseAndWait);
    assert_eq!(g.request(2, false), Act::Open(2));
    assert_eq!(g.timeout(), None, "the old request is gone");
}

#[test]
fn a_held_activation_replaced_by_a_later_menu_request_never_runs() {
    #[derive(Debug, PartialEq)]
    enum Held {
        Activate,
        Menu,
    }
    let mut g = Gate::default();
    assert_eq!(g.request(Held::Activate, true), Act::CloseAndWait);
    // A right click while Start closes: the menu replaces the click's activation, and no second close is posted.
    assert_eq!(g.request(Held::Menu, true), Act::Wait);
    assert_eq!(g.foreground(false), Some(Held::Menu));
    assert_eq!(g.timeout(), None, "the activation is gone, not held twice");
}

#[test]
fn a_released_hold_is_queued_for_the_next_turn_once_and_the_latest_wins() {
    let mut g = Gate::default();
    let mut q = Queue::default();
    assert_eq!(g.request("a", true), Act::CloseAndWait);
    // The foreground handler releases the hold into the queue and runs nothing itself.
    q.put(g.foreground(false).expect("released"));
    assert_eq!(q.take(), Some("a"));
    assert_eq!(q.take(), None, "it runs once");
    q.put("b");
    q.put("c");
    assert_eq!(q.take(), Some("c"));
    assert_eq!(q.take(), None);
}

/// `Start is in front` as the dock reads it for a Start host window in the given cloaked state (`top_bar::start_is_front`:
/// only an open Start counts).
fn start_in_front(cloaked: bool) -> bool {
    use crate::top_bar::{start_front_of, StartFront};
    let host = "C:\\Windows\\SystemApps\\x\\SearchHost.exe";
    start_front_of("Windows.UI.Core.CoreWindow", host, cloaked) == StartFront::Open
}

#[test]
fn a_left_click_waits_for_a_visible_start_to_close_and_not_for_a_cloaked_one() {
    // Visible Start in front: the click is kept, Start is closed, the click goes when Start left the foreground.
    let mut g = Gate::default();
    assert_eq!(g.request("click", start_in_front(false)), Act::CloseAndWait);
    assert_eq!(g.foreground(start_in_front(false)), None);
    assert_eq!(g.foreground(false), Some("click"));
    // A closed Start still in front (cloaked): nothing to close, nothing to wait for; the click goes now.
    let mut g = Gate::default();
    assert_eq!(g.request("click", start_in_front(true)), Act::Open("click"));
    assert!(!g.waiting());
    assert_eq!(g.timeout(), None);
}

#[test]
fn a_cloaked_start_neither_holds_the_label_back_nor_counts_as_start_open() {
    let open = start_in_front(true);
    assert!(
        label_allowed(true, open),
        "the closed Start does not hide the label"
    );
    // Start was open, then closed and cloaked: the label of the icon under the cursor comes back.
    assert_eq!(label_step(true, open, false, Some(2)), LabelStep::Show(2));
    assert!(!label_allowed(true, start_in_front(false)));
}

#[test]
fn the_label_needs_the_setting_and_a_closed_start() {
    assert!(label_allowed(true, false));
    assert!(!label_allowed(true, true));
    assert!(!label_allowed(false, false));
    assert!(!label_allowed(false, true));
}

#[test]
fn a_shown_label_hides_when_start_opens_and_the_hovered_one_returns_when_it_closes() {
    assert_eq!(label_step(false, true, true, Some(2)), LabelStep::Hide);
    assert_eq!(
        label_step(false, true, false, Some(2)),
        LabelStep::Keep,
        "no label shown: nothing to hide"
    );
    assert_eq!(label_step(true, false, false, Some(2)), LabelStep::Show(2));
    assert_eq!(
        label_step(true, false, false, None),
        LabelStep::Keep,
        "the cursor is not on an icon"
    );
    assert_eq!(label_step(true, true, false, Some(2)), LabelStep::Keep);
    assert_eq!(label_step(false, false, true, Some(2)), LabelStep::Keep);
}
