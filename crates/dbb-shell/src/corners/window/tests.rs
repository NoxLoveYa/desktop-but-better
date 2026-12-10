//! The user data of the corner window: the delay and the visit flag share one word.

use super::*;

#[test]
fn the_first_move_of_a_visit_arms_the_hover_with_the_delay() {
    assert_eq!(entry(with_delay(0, 300)), Entry::Hover(300));
    assert_eq!(entry(with_delay(0, 1500)), Entry::Hover(1500));
}

#[test]
fn a_delay_of_zero_is_immediate_never_a_hover_of_zero() {
    assert_eq!(entry(with_delay(0, 0)), Entry::Immediate);
}

#[test]
fn a_tracked_visit_arms_nothing_more() {
    assert_eq!(entry(with_delay(TRACKING, 300)), Entry::Tracked);
    assert_eq!(entry(with_delay(TRACKING, 0)), Entry::Tracked);
}

#[test]
fn changing_the_delay_keeps_the_visit_flag_and_back() {
    let flags = with_delay(TRACKING, 300);
    let next = with_delay(flags, 50);
    assert_eq!(next & TRACKING, TRACKING);
    assert_eq!(delay_of(next), 50);
    assert_eq!(delay_of(with_delay(next, 0)), 0);
    assert_eq!(with_delay(next, 0) & TRACKING, TRACKING);
}
