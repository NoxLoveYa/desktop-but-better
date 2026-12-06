use super::*;

fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
    Rect {
        left: l,
        top: t,
        right: rr,
        bottom: b,
    }
}

const REVEAL: Out = Out {
    slide: Some(SHOWN),
    timer: Timer::Cancel,
};
const ARM: Out = Out {
    slide: None,
    timer: Timer::Arm,
};
const CANCEL: Out = Out {
    slide: None,
    timer: Timer::Cancel,
};
const ARM_REVEAL: Out = Out {
    slide: None,
    timer: Timer::ArmReveal,
};

#[test]
fn a_hidden_dock_stays_put_until_the_cursor_is_on_the_trigger() {
    let mut m = Machine::new(true);
    assert!(m.is_hidden());
    assert_eq!(m.over(false), Out::NONE, "nothing wakes it");
    assert_eq!(m.hold(false), Out::NONE);
    assert_eq!(m.over(true), REVEAL);
    assert_eq!(m.phase(), Phase::Revealing);
    assert!(!m.is_hidden() && !m.is_settled_shown());
}

#[test]
fn reveal_then_leave_arms_the_timer_and_the_timer_hides() {
    let mut m = Machine::new(true);
    m.over(true);
    assert_eq!(
        m.done(),
        Out::NONE,
        "the cursor is still there: shown, no timer"
    );
    assert!(m.is_settled_shown());
    assert_eq!(m.over(false), ARM);
    assert_eq!(m.over(false), Out::NONE, "armed once");
    assert_eq!(
        m.timer(),
        Out {
            slide: Some(HIDDEN),
            timer: Timer::Keep
        }
    );
    assert_eq!(m.phase(), Phase::Hiding);
    assert_eq!(m.done(), Out::NONE);
    assert!(m.is_hidden());
}

#[test]
fn coming_back_before_the_timer_cancels_it() {
    let mut m = Machine::new(true);
    m.over(true);
    m.done();
    assert_eq!(m.over(false), ARM);
    assert_eq!(m.over(true), CANCEL);
    assert_eq!(m.over(true), Out::NONE);
    // A timer that fires anyway (it was already queued) finds the cursor there: nothing hides.
    assert_eq!(m.timer(), Out::NONE);
    assert_eq!(m.phase(), Phase::Shown);
}

#[test]
fn coming_back_while_it_hides_turns_it_around() {
    let mut m = Machine::new(false);
    assert_eq!(m.settle(), ARM);
    assert_eq!(m.timer().slide, Some(HIDDEN));
    assert_eq!(m.phase(), Phase::Hiding);
    assert_eq!(m.over(true), REVEAL, "back up from where it is");
    assert_eq!(m.phase(), Phase::Revealing);
    assert_eq!(m.done(), Out::NONE);
    assert!(m.is_settled_shown());
}

#[test]
fn leaving_during_the_reveal_arms_the_timer_at_once() {
    let mut m = Machine::new(true);
    m.over(true);
    assert_eq!(
        m.over(false),
        ARM,
        "still sliding up: the leave time counts already"
    );
    assert_eq!(m.done(), Out::NONE, "armed already");
    assert!(m.is_settled_shown());
    assert_eq!(m.timer().slide, Some(HIDDEN));
}

#[test]
fn a_drag_or_a_menu_holds_the_dock_open_when_the_cursor_is_away() {
    let mut m = Machine::new(true);
    m.over(true);
    m.done();
    assert_eq!(m.hold(true), Out::NONE);
    assert_eq!(m.over(false), Out::NONE, "held: no timer");
    assert_eq!(
        m.hold(false),
        ARM,
        "the hold ends away from the dock: the leave time starts then"
    );
    // A hold that begins while the timer runs cancels it.
    assert_eq!(m.hold(true), CANCEL);
    assert_eq!(
        m.timer(),
        Out::NONE,
        "a late timer does not hide a held dock"
    );
    assert!(m.is_settled_shown());
}

#[test]
fn a_hold_ending_over_the_dock_starts_nothing() {
    let mut m = Machine::new(true);
    m.over(true);
    m.done();
    m.hold(true);
    assert_eq!(m.hold(false), Out::NONE, "the cursor is over the dock");
}

#[test]
fn a_dock_switched_into_the_mode_hides_unless_the_cursor_is_on_it() {
    let mut away = Machine::new(false);
    assert_eq!(away.settle(), ARM);
    let mut on = Machine::new(false);
    on.over(true);
    assert_eq!(on.settle(), Out::NONE, "over it, nothing to do");
    let mut held = Machine::new(false);
    held.hold(true);
    assert_eq!(held.settle(), Out::NONE);
}

#[test]
fn a_hold_on_a_hidden_dock_reveals_it() {
    let mut m = Machine::new(true);
    assert_eq!(m.hold(true), REVEAL);
}

#[test]
fn done_means_the_phase_that_was_running() {
    let mut m = Machine::new(false);
    assert_eq!(m.done(), ARM, "nothing was sliding; the rule still holds");
    assert_eq!(m.phase(), Phase::Shown);
}

#[test]
fn only_autohide_hides() {
    assert!(enabled(DockSpace::Autohide));
    assert!(!enabled(DockSpace::Reserve) && !enabled(DockSpace::Overlay));
}

#[test]
fn the_trigger_is_one_pixel_along_the_monitor_bottom_as_wide_as_the_glass_at_rest() {
    let monitor = r(-2560, 0, 0, 1440);
    // The window (600 wide) is wider than the glass (400): the trigger is the glass, centred.
    assert_eq!(
        trigger_rect(r(-1500, 1300, -900, 1440), 400, monitor),
        r(-1400, 1439, -1000, 1440)
    );
    // A glass wider than the monitor is clamped to it.
    assert_eq!(
        trigger_rect(r(-3000, 1300, 100, 1440), 3000, monitor),
        r(-2560, 1439, 0, 1440)
    );
}

#[test]
fn a_monitor_under_the_trigger_makes_the_reveal_wait_for_a_dwell() {
    let own = r(0, 0, 2560, 1440);
    let trigger = r(1000, 1439, 1400, 1440);
    // Alone, or with neighbours beside or above: first move reveals.
    assert!(!monitor_below(trigger, &[own]));
    assert!(!monitor_below(
        trigger,
        &[
            own,
            r(2560, 0, 5120, 1440),
            r(-2560, 0, 0, 1440),
            r(0, -1080, 2560, 0)
        ]
    ));
    // A monitor under the span (touching the edge, wider or offset) makes it a pass-through edge.
    assert!(monitor_below(trigger, &[own, r(0, 1440, 2560, 2520)]));
    assert!(monitor_below(trigger, &[own, r(1300, 1440, 3860, 2520)]));
    // Below the span only: the cursor cannot slip into it from here.
    assert!(!monitor_below(trigger, &[own, r(1400, 1440, 3960, 2520)]));
    assert!(
        !monitor_below(trigger, &[own, r(0, 1500, 2560, 2520)]),
        "a gap: not reachable"
    );
}

#[test]
fn a_dock_switched_to_autohide_with_the_cursor_away_gets_the_leave_timer() {
    // Replaying the inputs (what `sync_autohide` did before) drops the `Arm` of the first call.
    let mut m = Machine::new(false);
    assert_eq!(m.over(false), ARM);
    assert_eq!(m.hold(false), Out::NONE);
    assert_eq!(m.settle(), Out::NONE, "the machine thinks the timer runs");
    // Setting the inputs without stepping and settling asks for it once.
    let mut m = Machine::with(false, false, false, true);
    assert_eq!(m.settle(), ARM);
    let mut over = Machine::with(false, true, false, true);
    assert_eq!(over.settle(), Out::NONE);
    let mut held = Machine::with(false, false, true, true);
    assert_eq!(held.settle(), Out::NONE);
}

// --- the cover rule (dock::dodge) ---------------------------------------------------------------------------

#[test]
fn a_dock_that_nothing_covers_never_hides() {
    // Switched into the mode with nothing in front of it: no timer.
    let mut m = Machine::with(false, false, false, false);
    assert_eq!(m.settle(), Out::NONE);
    // The cursor coming and going changes nothing: the dock is not on its way out.
    assert_eq!(m.over(true), Out::NONE);
    assert_eq!(m.over(false), Out::NONE);
    assert_eq!(m.hold(true), Out::NONE);
    assert_eq!(m.hold(false), Out::NONE);
    assert_eq!(m.timer(), Out::NONE);
    assert!(m.is_settled_shown());
}

#[test]
fn a_cover_that_begins_away_from_the_dock_hides_it_after_the_leave_time() {
    let mut m = Machine::with(false, false, false, false);
    m.settle();
    assert_eq!(m.cover(true), ARM);
    assert_eq!(m.cover(true), Out::NONE, "armed once");
    assert_eq!(
        m.timer(),
        Out {
            slide: Some(HIDDEN),
            timer: Timer::Keep
        }
    );
    assert_eq!(m.done(), Out::NONE);
    assert!(m.is_hidden());
}

#[test]
fn a_cover_that_begins_with_the_cursor_on_the_dock_waits_for_it_to_leave() {
    let mut m = Machine::with(false, true, false, false);
    m.settle();
    assert_eq!(m.cover(true), Out::NONE, "the cursor is on the dock");
    assert_eq!(m.over(false), ARM);
    assert_eq!(m.timer().slide, Some(HIDDEN));
}

#[test]
fn a_cover_that_ends_while_the_dock_is_hidden_brings_it_back_after_the_reveal_time() {
    let mut m = Machine::new(true);
    assert_eq!(
        m.cover(false),
        ARM_REVEAL,
        "the focus moved to the desktop or to a window that misses the dock"
    );
    assert!(m.is_hidden(), "not yet");
    assert_eq!(m.cover(false), Out::NONE, "waiting once");
    assert_eq!(m.timer(), REVEAL);
    assert_eq!(m.done(), Out::NONE);
    assert!(m.is_settled_shown());
    // And it stays when the cursor has nothing to do with it.
    assert_eq!(m.over(false), Out::NONE);
    assert_eq!(m.timer(), Out::NONE);
}

#[test]
fn a_cover_that_ends_while_it_hides_turns_it_around_and_while_the_timer_runs_cancels_it() {
    let mut m = Machine::with(false, false, false, true);
    assert_eq!(m.settle(), ARM);
    assert_eq!(m.cover(false), CANCEL, "the leave time was running");
    assert_eq!(m.timer(), Out::NONE, "a late timer does not hide it");
    let mut hiding = Machine::with(false, false, false, true);
    hiding.settle();
    hiding.timer();
    assert_eq!(hiding.phase(), Phase::Hiding);
    assert_eq!(hiding.cover(false), ARM_REVEAL);
    assert_eq!(hiding.timer(), REVEAL);
}

#[test]
fn switching_between_two_covering_apps_does_not_bring_the_dock_up() {
    // Alt+Tab: the foreground goes app A -> (nothing for a moment) -> app B; both are maximised.
    let mut m = Machine::new(true);
    assert_eq!(m.cover(false), ARM_REVEAL);
    assert_eq!(
        m.cover(true),
        CANCEL,
        "app B covers again before the reveal time: nothing happened"
    );
    assert!(m.is_hidden());
    assert_eq!(
        m.timer(),
        Out::NONE,
        "a timer that was queued anyway finds the cover back"
    );
    assert!(m.is_hidden());
    // Same while it is sliding down.
    let mut hiding = Machine::with(false, false, false, true);
    hiding.settle();
    hiding.timer();
    assert_eq!(hiding.cover(false), ARM_REVEAL);
    assert_eq!(hiding.cover(true), CANCEL);
    assert_eq!(hiding.done(), Out::NONE);
    assert!(hiding.is_hidden());
}

#[test]
fn minimising_an_app_with_another_covering_one_behind_does_not_reveal_but_the_last_one_does() {
    let mut m = Machine::new(true);
    // A is minimised (Clear), B comes to the front (covers): no reveal.
    assert_eq!(m.cover(false), ARM_REVEAL);
    assert_eq!(m.cover(true), CANCEL);
    assert!(m.is_hidden());
    // B is minimised and nothing else is there: the dock comes back after the reveal time.
    assert_eq!(m.cover(false), ARM_REVEAL);
    assert_eq!(m.timer(), REVEAL);
    assert_eq!(m.phase(), Phase::Revealing);
    assert_eq!(m.done(), Out::NONE);
    assert!(m.is_settled_shown());
}

#[test]
fn the_cursor_on_the_trigger_or_a_hold_does_not_wait_for_the_reveal_time() {
    let mut m = Machine::new(true);
    m.cover(false);
    assert_eq!(
        m.over(true),
        REVEAL,
        "the cursor reveals at once and ends the wait"
    );
    m.done();
    // The cover that ended meanwhile stays ended: leaving the dock arms nothing.
    assert_eq!(m.over(false), Out::NONE);
    assert_eq!(m.timer(), Out::NONE);
    assert!(m.is_settled_shown());
    // A cursor already on the trigger when the cover ends: no wait.
    let mut on = Machine::new(true);
    on.over(true);
    on.done();
    assert_eq!(on.cover(false), Out::NONE);
    // A hold ends the wait too.
    let mut held = Machine::new(true);
    held.cover(false);
    assert_eq!(held.hold(true), REVEAL);
}

#[test]
fn a_cover_that_ends_while_the_dock_is_shown_acts_at_once() {
    let mut m = Machine::with(false, false, false, true);
    assert_eq!(m.settle(), ARM);
    assert_eq!(
        m.cover(false),
        CANCEL,
        "no reveal to wait for: the leave time just stops"
    );
    assert_eq!(
        m.cover(true),
        ARM,
        "and starts again when the cover returns"
    );
}

#[test]
fn a_dock_revealed_by_the_edge_under_a_cover_hides_again_after_the_leave_time() {
    let mut m = Machine::new(true);
    assert_eq!(m.over(true), REVEAL, "the cursor touched the bottom edge");
    m.done();
    assert_eq!(m.cover(true), Out::NONE, "still covered, still hovered");
    assert_eq!(m.over(false), ARM);
    assert_eq!(m.timer().slide, Some(HIDDEN));
}

#[test]
fn a_dock_revealed_by_the_edge_stays_when_the_cover_ended_meanwhile() {
    let mut m = Machine::new(true);
    m.over(true);
    m.done();
    assert_eq!(m.cover(false), Out::NONE);
    assert_eq!(
        m.over(false),
        Out::NONE,
        "the rule says show: no leave time"
    );
    assert_eq!(m.timer(), Out::NONE);
    assert!(m.is_settled_shown());
    // The cover comes back while the cursor is away: it hides after the leave time.
    assert_eq!(m.cover(true), ARM);
}

#[test]
fn a_menu_or_a_drag_holds_the_dock_under_a_cover_and_the_cover_ending_changes_nothing_then() {
    let mut m = Machine::new(true);
    m.over(true);
    m.done();
    m.hold(true);
    m.over(false);
    assert_eq!(m.cover(true), Out::NONE);
    assert_eq!(m.cover(false), Out::NONE);
    assert_eq!(m.cover(true), Out::NONE);
    assert_eq!(
        m.hold(false),
        ARM,
        "the hold ends away from the dock under a cover"
    );
}

// --- Start open on the dock's monitor -----------------------------------------------------------------------------

#[test]
fn start_opening_reveals_a_hidden_dock_and_keeps_it_up_under_a_cover() {
    let mut m = Machine::new(true);
    assert_eq!(m.start_open(true), REVEAL);
    assert_eq!(m.phase(), Phase::Revealing);
    assert_eq!(
        m.done(),
        Out::NONE,
        "up, nothing to arm while Start is open"
    );
    // A cover (the game is still there) does not start the leave time while Start is open.
    assert_eq!(m.cover(true), Out::NONE);
    assert_eq!(m.timer(), Out::NONE);
    assert!(m.is_settled_shown());
    // Asking again changes nothing.
    assert_eq!(m.start_open(true), Out::NONE);
}

#[test]
fn start_closing_hands_back_to_the_autohide_rule() {
    let mut m = Machine::new(true);
    m.start_open(true);
    m.done();
    // The game covers the dock; the cursor is elsewhere: the leave time starts and the timer hides it.
    assert_eq!(m.start_open(false), ARM);
    assert_eq!(
        m.timer(),
        Out {
            slide: Some(HIDDEN),
            timer: Timer::Keep
        }
    );
    assert_eq!(m.done(), Out::NONE);
    assert!(m.is_hidden());
}

#[test]
fn start_closing_leaves_a_dock_the_cursor_or_a_menu_holds_and_one_nothing_covers() {
    for (over, held, cover) in [
        (true, false, true),
        (false, true, true),
        (false, false, false),
    ] {
        let mut m = Machine::with(true, over, held, cover);
        m.start_open(true);
        m.done();
        let out = m.start_open(false);
        assert_eq!(
            out.timer,
            Timer::Keep,
            "over {over}, held {held}, cover {cover}"
        );
        assert!(m.is_settled_shown());
    }
    // The cursor leaves later: the usual leave time.
    let mut m = Machine::with(true, true, false, true);
    m.start_open(true);
    m.done();
    m.start_open(false);
    assert_eq!(m.over(false), ARM);
}

#[test]
fn start_ends_a_pending_reveal_wait_and_a_dock_made_while_start_is_up_comes_up() {
    let mut m = Machine::new(true);
    assert_eq!(m.cover(false), ARM_REVEAL);
    assert_eq!(m.start_open(true), REVEAL, "no waiting for the reveal time");
    // A dock switched into the mode while Start is open: `settle` leaves it shown and arms nothing.
    let mut shown = Machine::with(false, false, false, true).with_start(true);
    assert_eq!(shown.settle(), Out::NONE);
    let mut fresh = Machine::new(true).with_start(true);
    assert_eq!(fresh.settle(), REVEAL);
}

#[test]
fn only_the_dock_on_starts_monitor_counts() {
    assert!(start_on_monitor(Some("\\\\.\\DISPLAY2"), "\\\\.\\DISPLAY2"));
    assert!(!start_on_monitor(
        Some("\\\\.\\DISPLAY2"),
        "\\\\.\\DISPLAY1"
    ));
    assert!(!start_on_monitor(None, "\\\\.\\DISPLAY1"));
}
