use super::*;

#[test]
fn answers_queue_in_order_and_are_taken_once() {
    // No app window exists in a test: the post fails, the answers still wait.
    take_confirms();
    post_confirm(Confirm::Revert);
    post_confirm(Confirm::Dismissed(3));
    assert_eq!(
        take_confirms(),
        [Confirm::Revert, Confirm::Dismissed(3)],
        "in the order they came"
    );
    assert!(take_confirms().is_empty());
}

#[test]
fn a_display_post_that_fails_clears_the_one_in_flight_flag() {
    post_display();
    assert!(!DISPLAY_PENDING.load(Ordering::Acquire));
    DISPLAY_PENDING.store(true, Ordering::Release);
    post_display();
    assert!(DISPLAY_PENDING.load(Ordering::Acquire));
    take_display();
    assert!(!DISPLAY_PENDING.load(Ordering::Acquire));
}
