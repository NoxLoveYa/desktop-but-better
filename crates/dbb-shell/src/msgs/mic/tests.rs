use super::*;

#[test]
fn a_mic_post_that_fails_clears_the_one_in_flight_flag() {
    // No app window exists in a test: the post fails and clears the flag; with the flag set nothing is posted.
    post_mic();
    assert!(!MIC_PENDING.load(Ordering::Acquire));
    MIC_PENDING.store(true, Ordering::Release);
    post_mic();
    assert!(MIC_PENDING.load(Ordering::Acquire));
    take_mic();
    assert!(!MIC_PENDING.load(Ordering::Acquire));
}

#[test]
fn the_hotkey_id_is_not_the_docks() {
    assert_ne!(MIC_HOTKEY_ID, crate::dock::wm::HOTKEY_ESC);
}
