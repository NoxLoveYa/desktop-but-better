use super::*;

/// A fake clock: the tests set the time themselves.
struct Clock(u64);

#[test]
fn tickets_are_new_and_never_zero() {
    let mut w = Waiter::default();
    let (a, b) = (w.issue(), w.issue());
    assert!(a > 0 && b > a);
}

#[test]
fn the_timer_is_armed_for_the_rest_of_the_budget() {
    let mut w = Waiter::default();
    let t = w.issue();
    // asked at 1000, the build runs 40 ms later
    assert_eq!(w.begin(t, 1000, 1040), Begin::Armed(110));
    assert!(w.is_waiting());
}

#[test]
fn answer_first_opens_with_the_list_and_the_late_timer_is_ignored() {
    let mut w = Waiter::default();
    let t = w.issue();
    w.begin(t, 0, 5);
    assert!(w.answer(t));
    assert!(!w.is_waiting());
    let clock = Clock(150);
    assert_eq!(w.timer(clock.0), Timer::Idle);
}

#[test]
fn timer_first_opens_without_the_list_and_the_late_answer_is_ignored() {
    let mut w = Waiter::default();
    let t = w.issue();
    w.begin(t, 0, 5);
    let clock = Clock(150);
    assert_eq!(w.timer(clock.0), Timer::Open);
    assert!(!w.answer(t));
}

#[test]
fn a_timer_that_fires_early_is_armed_again() {
    let mut w = Waiter::default();
    let t = w.issue();
    w.begin(t, 0, 0);
    assert_eq!(w.timer(140), Timer::Rearm(10));
    assert!(w.is_waiting());
    assert_eq!(w.timer(150), Timer::Open);
}

#[test]
fn a_stale_ticket_is_ignored() {
    let mut w = Waiter::default();
    let old = w.issue();
    w.begin(old, 0, 5);
    let new = w.issue();
    w.begin(new, 100, 110);
    assert!(!w.answer(old));
    assert!(w.is_waiting());
    assert!(w.answer(new));
}

#[test]
fn a_replaced_wait_follows_the_new_deadline() {
    let mut w = Waiter::default();
    let old = w.issue();
    w.begin(old, 0, 5);
    let new = w.issue();
    w.begin(new, 100, 110);
    assert_eq!(w.timer(150), Timer::Rearm(100));
    assert_eq!(w.timer(250), Timer::Open);
}

#[test]
fn a_spent_budget_opens_at_once() {
    let mut w = Waiter::default();
    let t = w.issue();
    assert_eq!(w.begin(t, 0, 150), Begin::Expired);
    assert!(!w.is_waiting());
    assert!(!w.answer(t));
}

#[test]
fn cancel_stops_the_wait() {
    let mut w = Waiter::default();
    let t = w.issue();
    w.begin(t, 0, 0);
    w.cancel();
    assert!(!w.answer(t));
    assert_eq!(w.timer(500), Timer::Idle);
}

#[test]
fn the_real_clock_does_not_go_back() {
    let a = now_ms();
    assert!(now_ms() >= a);
}
