use super::*;

#[test]
fn refraction_is_on_only_when_the_setting_is_and_the_content_does_not_keep_plain_glass() {
    assert!(refraction_setting(true, true));
    assert!(
        !refraction_setting(true, false),
        "plain glass for this popup"
    );
    assert!(!refraction_setting(false, true));
    assert!(!refraction_setting(false, false));
}

#[test]
fn the_glass_is_drawn_as_always_unless_the_content_hides_it() {
    assert_eq!(glass_step(false, false, true), GlassStep::Draw);
    assert_eq!(glass_step(false, false, false), GlassStep::Draw);
}

#[test]
fn a_glass_hidden_from_the_start_is_not_drawn_and_shows_when_the_content_lets_it() {
    assert_eq!(glass_step(false, true, false), GlassStep::Skip);
    assert_eq!(glass_step(true, true, true), GlassStep::Skip);
    assert_eq!(glass_step(true, false, true), GlassStep::Reveal);
}

#[test]
fn a_glass_that_was_drawn_is_taken_off_the_screen_when_the_content_hides_it() {
    assert_eq!(glass_step(false, true, true), GlassStep::Hide);
}

#[test]
fn only_the_window_that_asked_takes_the_alt_keys_and_it_stops_on_request() {
    assert!(!takes_alt_keys(0));
    assert!(!takes_alt_keys(0x1000));
    start_alt_keys(0x1000);
    assert!(takes_alt_keys(0x1000));
    assert!(!takes_alt_keys(0x2000), "another popup's window");
    stop_alt_keys(0x2000);
    assert!(
        takes_alt_keys(0x1000),
        "a window that never asked leaves it"
    );
    stop_alt_keys(0x1000);
    assert!(!takes_alt_keys(0x1000));
    assert!(!takes_alt_keys(0));
}
