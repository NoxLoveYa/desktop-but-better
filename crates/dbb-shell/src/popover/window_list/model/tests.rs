use super::*;

fn card(hwnd: Hwnd) -> Card {
    Card {
        hwnd,
        title: format!("window {hwnd}"),
        minimized: false,
    }
}

fn list(hwnds: &[Hwnd], front: Option<Hwnd>) -> List {
    List::new(hwnds.iter().map(|&h| card(h)).collect(), front)
}

fn hwnds(l: &List) -> Vec<Hwnd> {
    l.cards().iter().map(|c| c.hwnd).collect()
}

fn title(h: Hwnd) -> String {
    format!("new {h}")
}

fn windows(of: &[Hwnd]) -> Vec<(Hwnd, bool)> {
    of.iter().map(|&h| (h, false)).collect()
}

#[test]
fn the_selection_starts_on_the_front_window_else_on_the_first_card() {
    assert_eq!(list(&[1, 2, 3], Some(3)).selected(), 2);
    assert_eq!(list(&[1, 2, 3], None).selected(), 0);
    assert_eq!(
        list(&[1, 2, 3], Some(99)).selected(),
        0,
        "a front that is not a card"
    );
    assert_eq!(list(&[], None).selected(), 0);
    assert_eq!(list(&[], None).selected_hwnd(), None);
}

#[test]
fn select_stays_on_a_card() {
    let mut l = list(&[1, 2, 3], None);
    l.select(2);
    assert_eq!(l.selected_hwnd(), Some(3));
    l.select(40);
    assert_eq!(l.selected(), 2);
}

#[test]
fn picking_the_front_card_minimises_it_and_any_other_activates() {
    let l = list(&[1, 2, 3], Some(2));
    assert_eq!(l.pick(1, |_| false), Some(Pick::Minimize(2)));
    assert_eq!(l.pick(0, |_| false), Some(Pick::Activate(1)));
    assert_eq!(l.pick(2, |_| false), Some(Pick::Activate(3)));
    assert_eq!(l.pick(9, |_| false), None, "no such card");
}

#[test]
fn the_front_card_is_activated_when_the_window_got_minimised_meanwhile() {
    let l = list(&[1, 2], Some(1));
    assert_eq!(l.pick(0, |h| h == 1), Some(Pick::Activate(1)));
}

#[test]
fn with_no_front_window_every_pick_activates() {
    let l = list(&[1, 2], None);
    assert_eq!(l.pick(0, |_| false), Some(Pick::Activate(1)));
    assert_eq!(l.pick(1, |_| false), Some(Pick::Activate(2)));
}

#[test]
fn a_window_that_closed_loses_its_card_and_the_others_keep_their_places() {
    let mut l = list(&[1, 2, 3], None);
    assert!(l.update(&windows(&[1, 3]), title));
    assert_eq!(hwnds(&l), [1, 3]);
    assert_eq!(
        l.cards()[1].title,
        "window 3",
        "the title of the open time stays"
    );
}

#[test]
fn the_selection_stays_on_its_window_when_an_earlier_card_goes() {
    let mut l = list(&[1, 2, 3], None);
    l.select(2);
    l.update(&windows(&[2, 3]), title);
    assert_eq!(l.selected_hwnd(), Some(3));
    assert_eq!(l.selected(), 1);
}

#[test]
fn a_selected_card_that_goes_gives_the_selection_to_the_card_at_its_place() {
    let mut l = list(&[1, 2, 3], None);
    l.select(1);
    l.update(&windows(&[1, 3]), title);
    assert_eq!(l.selected_hwnd(), Some(3), "the next card took the place");
    let mut l = list(&[1, 2, 3], None);
    l.select(2);
    l.update(&windows(&[1, 2]), title);
    assert_eq!(l.selected_hwnd(), Some(2), "the last card at most");
}

#[test]
fn a_new_window_comes_at_the_end_with_its_title_and_the_order_does_not_follow_the_model() {
    let mut l = list(&[1, 2], None);
    // The model has the windows most recent first: 2 was activated, 3 is new.
    assert!(l.update(&windows(&[3, 2, 1]), title));
    assert_eq!(hwnds(&l), [1, 2, 3]);
    assert_eq!(l.cards()[2].title, "new 3");
}

#[test]
fn the_minimised_flags_follow_the_model() {
    let mut l = list(&[1, 2], None);
    assert!(l.update(&[(1, true), (2, false)], title));
    assert_eq!(
        l.cards().iter().map(|c| c.minimized).collect::<Vec<_>>(),
        [true, false]
    );
}

#[test]
fn the_same_windows_again_change_nothing() {
    let mut l = list(&[1, 2], Some(2));
    assert!(!l.update(&windows(&[2, 1]), title));
    assert_eq!(l.selected(), 1);
}

#[test]
fn the_front_mark_goes_with_its_window() {
    let mut l = list(&[1, 2], Some(2));
    l.update(&windows(&[1]), title);
    assert_eq!(l.pick(0, |_| false), Some(Pick::Activate(1)));
    // It does not come back for a new window with the same handle.
    l.update(&windows(&[1, 2]), title);
    assert_eq!(l.pick(1, |_| false), Some(Pick::Activate(2)));
}

#[test]
fn no_windows_left_is_an_empty_list() {
    let mut l = list(&[1, 2], None);
    assert!(l.update(&[], title));
    assert!(l.is_empty());
    assert_eq!(l.selected(), 0);
}
