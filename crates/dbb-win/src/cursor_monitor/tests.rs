use super::*;

const DWELL: u32 = 350;

fn d() -> Dwell<u8> {
    let mut d = Dwell::new(DWELL);
    d.set_home(Some(1));
    d
}

#[test]
fn the_home_monitor_starts_nothing() {
    let mut d = d();
    assert_eq!(d.on_cursor(0, Some(1)), Wake::None);
    assert_eq!(d.on_cursor(10, None), Wake::None);
    assert_eq!(d.pending(), None);
}

#[test]
fn another_monitor_arms_the_dwell_once() {
    let mut d = d();
    assert_eq!(d.on_cursor(0, Some(2)), Wake::Arm(DWELL));
    // The cursor keeps moving on monitor 2: the timer is left alone.
    assert_eq!(d.on_cursor(40, Some(2)), Wake::None);
    assert_eq!(d.on_cursor(80, Some(2)), Wake::None);
    assert_eq!(d.pending(), Some(2));
}

#[test]
fn staying_for_the_dwell_moves_home_to_the_new_monitor() {
    let mut d = d();
    d.on_cursor(100, Some(2));
    assert_eq!(d.due(450, Some(2), false), Due::Move(2));
    assert_eq!(d.home(), Some(2));
    assert_eq!(d.pending(), None);
    // The cursor is home now: nothing more to do, and going back starts a new dwell.
    assert_eq!(d.on_cursor(460, Some(2)), Wake::None);
    assert_eq!(d.on_cursor(470, Some(1)), Wake::Arm(DWELL));
}

#[test]
fn a_quick_pass_through_never_moves() {
    let mut d = d();
    assert_eq!(d.on_cursor(0, Some(2)), Wake::Arm(DWELL));
    assert_eq!(d.on_cursor(200, Some(1)), Wake::Cancel);
    assert_eq!(d.pending(), None);
    // A timer that fires anyway (already queued) finds nothing.
    assert_eq!(d.due(350, Some(1), false), Due::Nothing);
    assert_eq!(d.home(), Some(1));
}

#[test]
fn going_on_to_a_third_monitor_restarts_the_dwell() {
    let mut d = d();
    d.on_cursor(0, Some(2));
    assert_eq!(d.on_cursor(300, Some(3)), Wake::Arm(DWELL));
    // The old deadline (350) is too early for the new dwell (since 300).
    assert_eq!(d.due(350, Some(3), false), Due::Rearm(300));
    assert_eq!(d.due(650, Some(3), false), Due::Move(3));
}

#[test]
fn a_timer_that_finds_the_cursor_elsewhere_follows_it() {
    let mut d = d();
    d.on_cursor(0, Some(2));
    // The cursor jumped (`SetCursorPos`: no raw input) to monitor 3 and the timer fires: dwell restarts there.
    assert_eq!(d.due(350, Some(3), false), Due::Rearm(DWELL));
    assert_eq!(d.pending(), Some(3));
    // ...or back home: nothing.
    assert_eq!(d.due(700, Some(1), false), Due::Nothing);
    assert_eq!(d.pending(), None);
}

#[test]
fn an_early_timer_waits_for_the_rest() {
    let mut d = d();
    d.on_cursor(0, Some(2));
    assert_eq!(d.due(340, Some(2), false), Due::Rearm(10));
    assert_eq!(d.due(350, Some(2), false), Due::Move(2));
}

#[test]
fn a_held_mouse_button_postpones_the_move_until_it_ends() {
    let mut d = d();
    d.on_cursor(0, Some(2));
    assert_eq!(d.due(350, Some(2), true), Due::Rearm(HOLD_RECHECK_MS));
    assert_eq!(d.due(450, Some(2), true), Due::Rearm(HOLD_RECHECK_MS));
    assert_eq!(d.due(550, Some(2), false), Due::Move(2));
}

#[test]
fn a_new_home_ends_the_dwell() {
    let mut d = d();
    d.on_cursor(0, Some(2));
    assert_eq!(d.set_home(Some(2)), Wake::Cancel);
    assert_eq!(
        d.on_cursor(10, Some(2)),
        Wake::None,
        "the cursor is on the home monitor now"
    );
    assert_eq!(d.set_home(Some(2)), Wake::None, "nothing to cancel");
}

#[test]
fn the_cursor_off_every_monitor_cancels() {
    let mut d = d();
    d.on_cursor(0, Some(2));
    assert_eq!(d.on_cursor(100, None), Wake::Cancel);
}

#[test]
fn a_point_belongs_to_the_monitor_that_holds_it() {
    let rects = [(1u8, 0, 0, 2560, 1440), (2, -2560, 0, 0, 1440)];
    assert_eq!(monitor_at(rects, 10, 10), Some(1));
    assert_eq!(monitor_at(rects, -1, 700), Some(2));
    assert_eq!(
        monitor_at(rects, 0, 700),
        Some(1),
        "the right and bottom edges belong to the next one"
    );
    assert_eq!(monitor_at(rects, 100, 1440), None);
    assert_eq!(monitor_at(rects, -3000, 0), None);
}

#[test]
fn the_first_input_of_a_burst_arms_the_check_and_the_rest_are_stragglers() {
    let mut g = Gate::default();
    assert_eq!(g, Gate::Listening);
    assert!(g.on_input(), "the first one arms the timer and unregisters");
    assert_eq!(g, Gate::Waiting);
    // Reports that were already queued when the device was removed.
    assert!(!g.on_input());
    assert!(!g.on_input());
    assert_eq!(g, Gate::Waiting);
}

#[test]
fn the_check_registers_the_device_again_once_and_a_new_burst_starts() {
    let mut g = Gate::default();
    assert!(g.on_input());
    assert!(g.on_timer(), "a check was pending");
    assert_eq!(g, Gate::Listening);
    assert!(!g.on_timer(), "a stray timer message asks for nothing");
    assert!(g.on_input(), "the next burst arms again");
}

#[test]
fn a_timer_that_cannot_be_armed_leaves_the_device_registered() {
    let mut g = Gate::default();
    assert!(g.on_input());
    g.arm_failed();
    assert_eq!(g, Gate::Listening);
    assert!(g.on_input(), "the next report tries again");
}

#[test]
fn a_failed_registration_keeps_the_check_pending_for_another_try() {
    let mut g = Gate::default();
    g.on_input();
    assert!(g.on_timer());
    g.register_failed();
    assert_eq!(g, Gate::Waiting);
    assert!(!g.on_input(), "no second timer: the retry is already armed");
    assert!(g.on_timer(), "the retry fires and registers again");
}

#[test]
fn only_one_source_can_be_alive_per_process() {
    let first = Claim::take().expect("nothing else holds it");
    assert!(Claim::take().is_none(), "raw input is per process");
    drop(first);
    assert!(Claim::take().is_some(), "released with the source");
}
