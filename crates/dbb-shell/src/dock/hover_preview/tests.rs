use super::*;

const A: Icon = Icon { bar: 1, hash: 10 };
const B: Icon = Icon { bar: 1, hash: 20 };

fn at(t0: Instant, ms: u64) -> Instant {
    t0 + Duration::from_millis(ms)
}

/// A machine with the preview of `A` open, the pointer on its icon, at `t0`.
fn open_on_a(t0: Instant) -> Machine {
    let mut m = Machine::new();
    m.hover(t0, Some(A));
    assert_eq!(m.timer(at(t0, OPEN_MS)), Some(Action::Open(A)));
    m
}

#[test]
fn nothing_runs_at_rest() {
    let t0 = Instant::now();
    let mut m = Machine::new();
    assert_eq!(m.deadline(), None);
    assert!(!m.is_open() && !m.wants_esc());
    assert_eq!(m.hover(t0, None), None);
    assert_eq!(m.timer(t0), None);
    assert_eq!(m.deadline(), None);
}

#[test]
fn the_preview_opens_after_the_pointer_rested_on_the_icon() {
    let t0 = Instant::now();
    let mut m = Machine::new();
    assert_eq!(m.hover(t0, Some(A)), None, "no preview at the first move");
    assert_eq!(m.deadline(), Some(at(t0, OPEN_MS)));
    assert_eq!(m.timer(at(t0, OPEN_MS - 1)), None, "not yet");
    assert_eq!(m.timer(at(t0, OPEN_MS)), Some(Action::Open(A)));
    assert_eq!(m.open_icon(), Some(A));
    // The pointer is on the icon: nothing is armed while the preview stays.
    assert_eq!(m.deadline(), None);
}

#[test]
fn leaving_the_icon_before_the_delay_cancels_it() {
    let t0 = Instant::now();
    let mut m = Machine::new();
    m.hover(t0, Some(A));
    assert_eq!(m.hover(at(t0, 100), None), None);
    assert_eq!(m.deadline(), None, "no timer armed once nothing waits");
    assert_eq!(m.timer(at(t0, 1000)), None);
    assert!(!m.is_open());
}

#[test]
fn another_icon_while_waiting_restarts_the_delay() {
    let t0 = Instant::now();
    let mut m = Machine::new();
    m.hover(t0, Some(A));
    assert_eq!(m.hover(at(t0, 300), Some(B)), None);
    assert_eq!(m.deadline(), Some(at(t0, 300 + OPEN_MS)));
    assert_eq!(m.timer(at(t0, OPEN_MS)), None);
    assert_eq!(m.timer(at(t0, 300 + OPEN_MS)), Some(Action::Open(B)));
}

#[test]
fn the_same_icon_again_keeps_the_original_delay() {
    let t0 = Instant::now();
    let mut m = Machine::new();
    m.hover(t0, Some(A));
    // A hover event that repeats (the effect fires on change, but a magnified frame can repeat it).
    assert_eq!(m.hover(at(t0, 200), Some(A)), None);
    assert_eq!(m.deadline(), Some(at(t0, OPEN_MS)));
}

#[test]
fn with_a_preview_open_another_icon_switches_at_once() {
    let t0 = Instant::now();
    let mut m = open_on_a(t0);
    assert_eq!(m.hover(at(t0, 500), Some(B)), Some(Action::Open(B)));
    assert_eq!(m.open_icon(), Some(B));
    assert_eq!(m.deadline(), None);
}

#[test]
fn a_preview_that_closed_less_than_300_ms_ago_lets_the_next_icon_open_at_once() {
    let t0 = Instant::now();
    let mut m = open_on_a(t0);
    assert_eq!(m.close(at(t0, 1000)), Some(Action::Close));
    assert_eq!(
        m.hover(at(t0, 1000 + SWITCH_MS - 1), Some(B)),
        Some(Action::Open(B))
    );

    let mut m = open_on_a(t0);
    m.close(at(t0, 1000));
    assert_eq!(m.hover(at(t0, 1000 + SWITCH_MS), Some(B)), None, "too late");
    assert_eq!(m.deadline(), Some(at(t0, 1000 + SWITCH_MS + OPEN_MS)));
}

#[test]
fn leaving_the_icon_closes_after_the_grace() {
    let t0 = Instant::now();
    let mut m = open_on_a(t0);
    assert_eq!(m.hover(at(t0, 1000), None), None);
    assert_eq!(m.deadline(), Some(at(t0, 1000 + GRACE_MS)));
    assert_eq!(m.timer(at(t0, 1000 + GRACE_MS - 1)), None);
    assert!(m.is_open());
    assert_eq!(m.timer(at(t0, 1000 + GRACE_MS)), Some(Action::Close));
    assert!(!m.is_open());
    assert_eq!(m.deadline(), None, "no timer after the close");
}

#[test]
fn a_repeated_leave_does_not_extend_the_grace() {
    let t0 = Instant::now();
    let mut m = open_on_a(t0);
    m.hover(at(t0, 1000), None);
    m.hover(at(t0, 1200), None);
    assert_eq!(m.deadline(), Some(at(t0, 1000 + GRACE_MS)));
}

#[test]
fn coming_back_to_the_icon_within_the_grace_keeps_the_preview() {
    let t0 = Instant::now();
    let mut m = open_on_a(t0);
    m.hover(at(t0, 1000), None);
    assert_eq!(m.hover(at(t0, 1200), Some(A)), None);
    assert_eq!(m.deadline(), None);
    assert_eq!(m.timer(at(t0, 5000)), None);
    assert!(m.is_open());
}

#[test]
fn an_icon_without_a_preview_lets_the_open_one_go_after_the_grace() {
    let t0 = Instant::now();
    let mut m = open_on_a(t0);
    // A pinned app that is not running: `target` gives `None`.
    assert_eq!(m.hover(at(t0, 1000), None), None);
    assert_eq!(m.timer(at(t0, 1000 + GRACE_MS)), Some(Action::Close));
}

#[test]
fn moving_from_the_icon_up_into_the_preview_keeps_it_open() {
    let t0 = Instant::now();
    let mut m = open_on_a(t0);
    // The pointer leaves the icon: the grace starts; it crosses the gap and enters the preview in time.
    m.hover(at(t0, 1000), None);
    m.preview_entered(at(t0, 1100));
    assert_eq!(m.deadline(), None, "the grace is cancelled");
    assert_eq!(m.timer(at(t0, 5000)), None);
    assert!(m.is_open() && m.wants_esc());
}

#[test]
fn the_preview_may_hear_of_the_pointer_before_the_dock_does() {
    let t0 = Instant::now();
    let mut m = open_on_a(t0);
    m.preview_entered(at(t0, 1000));
    m.hover(at(t0, 1010), None);
    assert_eq!(m.deadline(), None);
    assert!(m.is_open());
}

#[test]
fn leaving_the_preview_closes_it_after_the_grace_unless_the_pointer_goes_back() {
    let t0 = Instant::now();
    let mut m = open_on_a(t0);
    m.hover(at(t0, 1000), None);
    m.preview_entered(at(t0, 1100));
    m.preview_left(at(t0, 2000));
    assert!(!m.wants_esc(), "Esc is wanted only with the pointer on it");
    assert_eq!(m.deadline(), Some(at(t0, 2000 + GRACE_MS)));
    // Back down on the icon in time.
    m.hover(at(t0, 2100), Some(A));
    assert_eq!(m.deadline(), None);

    // Or not.
    m.hover(at(t0, 3000), None);
    m.preview_entered(at(t0, 3100));
    m.preview_left(at(t0, 3200));
    assert_eq!(m.timer(at(t0, 3200 + GRACE_MS)), Some(Action::Close));
}

#[test]
fn a_click_a_menu_a_drag_or_the_dock_hiding_close_it_at_once() {
    // All of them are `close`: the caller names the reason, the machine does not tell them apart.
    let t0 = Instant::now();
    let mut m = open_on_a(t0);
    assert_eq!(m.close(at(t0, 600)), Some(Action::Close));
    assert!(!m.is_open());
    assert_eq!(m.deadline(), None);
    assert_eq!(m.close(at(t0, 601)), None, "nothing left to close");
}

#[test]
fn a_click_before_the_delay_ran_out_cancels_the_pending_preview() {
    let t0 = Instant::now();
    let mut m = Machine::new();
    m.hover(t0, Some(A));
    assert_eq!(m.close(at(t0, 100)), None, "nothing was open");
    assert_eq!(m.deadline(), None);
    assert_eq!(m.timer(at(t0, 1000)), None);
}

#[test]
fn a_close_with_the_pointer_still_on_the_icon_does_not_open_it_again() {
    let t0 = Instant::now();
    let mut m = open_on_a(t0);
    m.close(at(t0, 600));
    // No hover event comes while the pointer stays: nothing re-arms.
    assert_eq!(m.timer(at(t0, 10_000)), None);
    assert_eq!(m.deadline(), None);
}

#[test]
fn a_preview_that_closed_on_its_own_leaves_nothing_armed() {
    let t0 = Instant::now();
    let mut m = open_on_a(t0);
    m.hover(at(t0, 1000), None);
    m.closed_by_preview(at(t0, 1100));
    assert!(!m.is_open());
    assert_eq!(m.deadline(), None, "the grace is gone with it");
    assert_eq!(m.timer(at(t0, 5000)), None);
    // And it counts as a recent close for the next icon.
    assert_eq!(m.hover(at(t0, 1200), Some(B)), Some(Action::Open(B)));
}

#[test]
fn a_preview_that_could_not_be_shown_leaves_the_machine_idle() {
    let t0 = Instant::now();
    let mut m = open_on_a(t0);
    m.failed();
    assert!(!m.is_open());
    assert_eq!(m.deadline(), None);
    // Nothing was on screen, so the next icon waits the full delay.
    assert_eq!(m.hover(at(t0, 500), Some(B)), None);
}

#[test]
fn the_setting_off_means_no_preview() {
    assert_eq!(target(false, A, 3, false), None);
    assert_eq!(target(true, A, 3, false), Some(A));
    // And an app without a live window, or a drag, offers none either.
    assert_eq!(target(true, A, 0, false), None);
    assert_eq!(target(true, A, 3, true), None);

    // With nothing offered the machine never arms anything.
    let t0 = Instant::now();
    let mut m = Machine::new();
    assert_eq!(m.hover(t0, target(false, A, 3, false)), None);
    assert_eq!(m.deadline(), None);
}

#[test]
fn the_label_is_hidden_only_for_the_icon_whose_preview_is_open() {
    assert!(label_shown(None, 1, 10), "no preview: the label shows");
    assert!(!label_shown(Some(A), 1, 10));
    assert!(label_shown(Some(A), 1, 20), "another icon keeps its label");
    assert!(label_shown(Some(A), 2, 10), "the same item on another dock");
}

#[test]
fn the_label_follows_the_machine() {
    let t0 = Instant::now();
    let mut m = Machine::new();
    m.hover(t0, Some(A));
    assert!(
        label_shown(m.open_icon(), A.bar, A.hash),
        "waiting shows it"
    );
    m.timer(at(t0, OPEN_MS));
    assert!(!label_shown(m.open_icon(), A.bar, A.hash), "open hides it");
    m.close(at(t0, 1000));
    assert!(label_shown(m.open_icon(), A.bar, A.hash), "closed shows it");
}
