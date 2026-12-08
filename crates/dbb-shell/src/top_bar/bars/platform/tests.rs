use super::*;

#[test]
fn a_start_click_goes_to_the_launcher_only_when_it_is_on_and_the_post_went_out() {
    assert!(start_route(true, || true));
    assert!(
        !start_route(true, || false),
        "no app window to post to: Windows' Start"
    );
    assert!(
        !start_route(false, || panic!("the launcher is off: nothing is posted")),
        "launcher.enabled off: Windows' Start"
    );
}

#[test]
fn the_launcher_flag_is_what_the_app_set() {
    set_launcher_start(true);
    assert!(LAUNCHER_START.load(Ordering::Acquire));
    set_launcher_start(false);
    assert!(!LAUNCHER_START.load(Ordering::Acquire));
}
