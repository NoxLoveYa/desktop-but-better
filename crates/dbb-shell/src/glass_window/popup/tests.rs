use super::*;

#[test]
fn attaching_needs_another_thread_in_front() {
    assert!(needs_attach(7, 3), "another program's thread is in front");
    assert!(
        !needs_attach(3, 3),
        "our own thread is in front: nothing to join"
    );
    assert!(!needs_attach(0, 3), "no foreground window: nothing to join");
}
