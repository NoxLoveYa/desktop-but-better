use super::*;

#[test]
fn off_and_off_and_on_and_current_say_nothing() {
    assert!(note(false, Installed::Off).is_none());
    assert!(note(true, Installed::On).is_none());
}

#[test]
fn an_out_of_date_helper_is_an_error_that_says_how_to_update() {
    let s = note(true, Installed::OutOfDate).unwrap();
    assert!(s.error);
    assert!(
        s.text.contains("out of date") && s.text.contains("off and on"),
        "{}",
        s.text
    );
}

#[test]
fn on_without_a_helper_is_an_error_and_a_helper_left_behind_is_a_hint() {
    let missing = note(true, Installed::Off).unwrap();
    assert!(
        missing.error && missing.text.contains("not installed"),
        "{}",
        missing.text
    );
    for left in [Installed::On, Installed::OutOfDate] {
        let s = note(false, left).unwrap();
        assert!(!s.error && s.text.contains("still installed"), "{}", s.text);
    }
}

#[test]
fn the_end_of_a_request_says_what_happened() {
    assert!(!done(true, &Ok(())).error);
    assert!(done(true, &Ok(())).text.contains("installed"));
    assert!(done(false, &Ok(())).text.contains("removed"));
    let e = done(true, &Err("The administrator prompt was cancelled.".into()));
    assert!(
        e.error && e.text.contains("Could not install") && e.text.contains("cancelled"),
        "{}",
        e.text
    );
    assert!(done(false, &Err("x".into()))
        .text
        .contains("Could not remove"));
}

#[test]
fn a_busy_request_names_the_prompt_that_is_open() {
    let busy = dbb_admin_helper::setup::RequestError::Busy.to_string();
    let s = done(true, &Err(busy));
    assert!(
        s.error && s.text.contains("already showing an administrator prompt"),
        "{}",
        s.text
    );
}
