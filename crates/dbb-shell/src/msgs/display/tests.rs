use windows::Win32::{
    Foundation::{CloseHandle, WAIT_OBJECT_0},
    System::Threading::WaitForSingleObject,
};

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

fn signalled(event: HANDLE) -> bool {
    // SAFETY: a plain call on an event of this test.
    unsafe { WaitForSingleObject(event, 0) == WAIT_OBJECT_0 }
}

#[test]
fn a_notification_sets_the_event_the_quit_path_waits_on() {
    // An event of this test: the process-wide one is set by every other test that posts.
    // SAFETY: plain calls; the event is closed at the end.
    let event = unsafe { CreateEventW(None, false, false, None) }.unwrap();
    assert!(!signalled(event));
    set_wake(Some(event.0 as isize));
    assert!(signalled(event));
    assert!(!signalled(event), "auto-reset: one wake per set");
    // Nothing to set: no event made, or none that could be.
    set_wake(None);
    set_wake(Some(0));
    assert!(!signalled(event));
    // SAFETY: closes the event made above.
    unsafe { CloseHandle(event).unwrap() };
}

#[test]
fn the_process_event_is_made_once() {
    let first = wake_event().expect("an event");
    assert_eq!(wake_event(), Some(first));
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
