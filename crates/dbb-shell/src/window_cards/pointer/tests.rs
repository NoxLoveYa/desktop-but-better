use super::*;

fn hit(index: usize, close: bool) -> Option<Hit> {
    Some(Hit { index, close })
}

#[test]
fn a_release_on_the_card_of_the_press_picks_it() {
    let mut p = Pointer::default();
    p.press(hit(2, false), Button::Primary);
    assert_eq!(
        p.release(hit(2, false), Button::Primary),
        Some(Click::Pick(2))
    );
    assert_eq!(
        p.release(hit(2, false), Button::Primary),
        None,
        "taken once"
    );
}

#[test]
fn a_release_elsewhere_is_no_click() {
    let mut p = Pointer::default();
    p.press(hit(2, false), Button::Primary);
    assert_eq!(p.release(hit(3, false), Button::Primary), None);
    p.press(hit(2, false), Button::Primary);
    assert_eq!(p.release(None, Button::Primary), None);
    assert_eq!(
        p.release(hit(2, false), Button::Primary),
        None,
        "the press was spent"
    );
    p.press(None, Button::Primary);
    assert_eq!(
        p.release(hit(2, false), Button::Primary),
        None,
        "a press outside the cards"
    );
}

#[test]
fn the_close_glyph_closes_only_when_press_and_release_are_on_it() {
    let mut p = Pointer::default();
    p.press(hit(1, true), Button::Primary);
    assert_eq!(
        p.release(hit(1, true), Button::Primary),
        Some(Click::Close(1))
    );
    p.press(hit(1, true), Button::Primary);
    assert_eq!(p.release(hit(1, false), Button::Primary), None);
    p.press(hit(1, false), Button::Primary);
    assert_eq!(p.release(hit(1, true), Button::Primary), None);
}

#[test]
fn the_middle_button_closes_the_card_it_went_down_on() {
    let mut p = Pointer::default();
    p.press(hit(4, false), Button::Middle);
    assert_eq!(
        p.release(hit(4, false), Button::Middle),
        Some(Click::Close(4))
    );
    p.press(hit(4, false), Button::Middle);
    assert_eq!(
        p.release(hit(4, false), Button::Primary),
        None,
        "another button"
    );
    p.press(hit(4, false), Button::Primary);
    assert_eq!(p.release(hit(4, false), Button::Middle), None);
}

#[test]
fn a_cancelled_press_is_forgotten() {
    let mut p = Pointer::default();
    p.press(hit(0, false), Button::Primary);
    p.cancel();
    assert_eq!(p.release(hit(0, false), Button::Primary), None);
}

#[test]
fn the_wheel_scrolls_a_row_a_notch_and_keeps_the_parts() {
    let mut p = Pointer::default();
    assert_eq!(p.scroll_rows(-NOTCH), 1, "towards the user is down");
    assert_eq!(p.scroll_rows(NOTCH), -1, "away from the user is up");
    // A smooth wheel: parts of a notch add up, in either direction.
    assert_eq!(p.scroll_rows(-40), 0);
    assert_eq!(p.scroll_rows(-40), 0);
    assert_eq!(p.scroll_rows(-40), 1);
    assert_eq!(
        p.scroll_rows(30),
        0,
        "the other way takes back what was left"
    );
    assert_eq!(p.scroll_rows(-NOTCH * 3), 2);
    assert_eq!(p.scroll_rows(-30), 1, "the 90 left and 30 more");
    assert_eq!(p.scroll_rows(0), 0);
}

#[test]
fn the_hover_is_the_card_and_whether_the_glyph_is_under_the_pointer() {
    assert_eq!(hover_of(hit(3, true)), (Some(3), true));
    assert_eq!(hover_of(hit(3, false)), (Some(3), false));
    assert_eq!(hover_of(None), (None, false));
}
