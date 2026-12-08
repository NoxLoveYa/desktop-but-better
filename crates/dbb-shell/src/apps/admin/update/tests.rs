use std::time::Duration;

use super::*;

#[test]
fn the_wait_ends_when_the_fullscreen_app_leaves() {
    // The only test that touches the gate: the app is the one writer.
    fullscreen_changed(true);
    assert!(fullscreen_now());
    let waiter = std::thread::spawn(|| {
        wait_for_no_fullscreen();
        fullscreen_now()
    });
    std::thread::sleep(Duration::from_millis(50));
    assert!(!waiter.is_finished(), "still waiting while it is in front");
    fullscreen_changed(true); // the same verdict again: nothing changes
    fullscreen_changed(false);
    assert!(
        !waiter.join().unwrap(),
        "woken, and no fullscreen app in front"
    );
    // With nothing in front the wait returns at once.
    wait_for_no_fullscreen();
}
