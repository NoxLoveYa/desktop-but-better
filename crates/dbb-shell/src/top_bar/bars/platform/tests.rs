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

#[test]
fn a_start_click_whose_press_closed_the_panel_does_not_open_it_again() {
    assert!(closed_by_the_press(true, true));
    assert!(!closed_by_the_press(true, false), "the user's own click");
    assert!(
        !closed_by_the_press(false, true),
        "no panel without the launcher: Windows' Start is the click's"
    );
    assert!(!closed_by_the_press(false, false));
}
