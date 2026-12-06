use super::*;

fn list(n: isize) -> Vec<Hwnd> {
    (1..=n).map(|i| i * 10).collect()
}

fn open(n: isize, front: Hwnd, reverse: bool) -> Session {
    Session::open(list(n), front, reverse).expect("a list")
}

#[test]
fn the_first_selection_is_the_second_window_when_the_front_one_is_in_the_list() {
    assert_eq!(initial_selection(&list(4), 10, false), 1);
    assert_eq!(open(4, 10, false).selected(), 1);
}

#[test]
fn the_front_window_is_skipped_wherever_it_is_in_the_list() {
    // The model may not have caught up with the foreground yet: the most recent other window is chosen.
    assert_eq!(initial_selection(&list(4), 30, false), 0);
}

#[test]
fn the_first_selection_is_the_first_window_when_the_front_one_is_not_in_the_list() {
    assert_eq!(initial_selection(&list(4), 999, false), 0);
    assert_eq!(initial_selection(&list(4), 0, false), 0);
}

#[test]
fn a_list_of_one_selects_that_window() {
    assert_eq!(initial_selection(&list(1), 10, false), 0);
    assert_eq!(initial_selection(&list(1), 999, true), 0);
}

#[test]
fn shift_tab_as_the_first_press_selects_the_last_window() {
    assert_eq!(initial_selection(&list(4), 10, true), 3);
    assert_eq!(initial_selection(&list(4), 999, true), 3);
}

#[test]
fn an_empty_list_has_no_session() {
    assert!(Session::open(Vec::new(), 10, false).is_none());
}

#[test]
fn next_and_prev_wrap() {
    let mut s = open(3, 999, false);
    assert_eq!(s.apply(Input::Prev), Outcome::Redraw);
    assert_eq!(s.selected(), 2, "from the first card back to the last");
    assert_eq!(s.apply(Input::Next), Outcome::Redraw);
    assert_eq!(s.selected(), 0, "and forward again");
    s.apply(Input::Next);
    s.apply(Input::Next);
    assert_eq!(s.apply(Input::Next), Outcome::Redraw);
    assert_eq!(s.selected(), 0);
}

#[test]
fn tab_and_the_horizontal_arrows_walk_like_next_and_prev() {
    let mut s = open(4, 999, false);
    s.apply(Input::Key(VK_TAB));
    s.apply(Input::Key(VK_RIGHT));
    assert_eq!(s.selected(), 2);
    s.apply(Input::Key(VK_LEFT));
    assert_eq!(s.selected(), 1);
}

#[test]
fn one_window_does_not_move() {
    let mut s = open(1, 10, false);
    assert_eq!(s.apply(Input::Next), Outcome::Nothing);
    assert_eq!(s.apply(Input::Prev), Outcome::Nothing);
    assert_eq!(s.selected(), 0);
}

#[test]
fn up_and_down_move_by_a_column() {
    // Three columns, seven cards: rows [0 1 2] [3 4 5] [6].
    let mut s = open(7, 999, false);
    s.set_cols(3);
    s.apply(Input::Hover(1));
    assert_eq!(s.apply(Input::Key(VK_DOWN)), Outcome::Redraw);
    assert_eq!(s.selected(), 4);
    s.apply(Input::Key(VK_DOWN));
    assert_eq!(
        s.selected(),
        6,
        "the last row has one card: the nearest to the column"
    );
    s.apply(Input::Key(VK_UP));
    assert_eq!(s.selected(), 3);
    s.apply(Input::Key(VK_UP));
    assert_eq!(s.selected(), 0);
}

#[test]
fn home_and_end_go_to_the_first_and_the_last_card() {
    let mut s = open(5, 999, false);
    s.apply(Input::Key(VK_END));
    assert_eq!(s.selected(), 4);
    s.apply(Input::Key(VK_HOME));
    assert_eq!(s.selected(), 0);
}

#[test]
fn hovering_a_card_selects_it() {
    let mut s = open(4, 10, false);
    assert_eq!(s.apply(Input::Hover(3)), Outcome::Redraw);
    assert_eq!(s.selected(), 3);
    assert_eq!(s.apply(Input::Hover(3)), Outcome::Nothing, "already there");
    assert_eq!(s.apply(Input::Hover(9)), Outcome::Nothing, "no such card");
    assert_eq!(s.selected(), 3);
}

#[test]
fn a_quick_tap_switches_without_the_glass_ever_showing() {
    let mut s = open(3, 10, false);
    assert_eq!(s.apply(Input::Commit), Outcome::Activate(20));
    assert!(!s.shown(), "no Show came before the commit");
}

#[test]
fn the_glass_shows_once_when_the_delay_ends() {
    let mut s = open(3, 10, false);
    assert_eq!(s.apply(Input::Timer), Outcome::Show);
    assert!(s.shown());
    assert_eq!(s.apply(Input::Timer), Outcome::Nothing);
    assert_eq!(s.apply(Input::Commit), Outcome::Activate(20));
}

#[test]
fn enter_and_a_click_switch_at_once() {
    let mut s = open(3, 10, false);
    assert_eq!(s.apply(Input::Key(VK_RETURN)), Outcome::Activate(20));
    let mut s = open(3, 10, false);
    assert_eq!(s.apply(Input::Click(2)), Outcome::Activate(30));
    let mut s = open(3, 10, false);
    assert_eq!(s.apply(Input::Click(7)), Outcome::Nothing, "no such card");
    assert!(!s.is_done());
}

#[test]
fn escape_cancels() {
    let mut s = open(3, 10, false);
    assert_eq!(s.apply(Input::Key(VK_ESCAPE)), Outcome::Cancel);
    assert!(s.is_done());
}

#[test]
fn a_finished_session_ignores_everything_after() {
    // The hook's Commit and the window's Alt up both arrive: one switch.
    let mut s = open(3, 10, false);
    assert_eq!(s.apply(Input::Commit), Outcome::Activate(20));
    assert_eq!(s.apply(Input::Commit), Outcome::Nothing);
    assert_eq!(s.apply(Input::Key(VK_ESCAPE)), Outcome::Nothing);
    assert_eq!(s.apply(Input::Next), Outcome::Nothing);
}

#[test]
fn delete_and_w_close_the_selected_window_and_the_session_goes_on() {
    let mut s = open(3, 10, false);
    assert_eq!(s.apply(Input::Key(VK_DELETE)), Outcome::Close(20));
    assert_eq!(s.apply(Input::Key(VK_W)), Outcome::Close(20));
    assert!(!s.is_done());
    assert_eq!(s.apply(Input::CloseClick(2)), Outcome::Close(30));
}

#[test]
fn other_keys_do_nothing() {
    let mut s = open(3, 10, false);
    assert_eq!(s.apply(Input::Key(0x51)), Outcome::Nothing, "Q");
    assert_eq!(s.apply(Input::Key(0x70)), Outcome::Nothing, "F1");
}

#[test]
fn a_closed_window_takes_its_card_away_and_the_selection_stays_on_its_window() {
    let mut s = open(4, 999, false);
    s.apply(Input::Hover(2));
    // Window 10 closed: the selection (window 30) moves up one place with it.
    assert_eq!(
        s.apply(Input::ListChanged(vec![20, 30, 40])),
        Outcome::Redraw
    );
    assert_eq!(s.selected_hwnd(), 30);
    assert_eq!(s.selected(), 1);
}

#[test]
fn when_the_selected_window_goes_the_selection_keeps_its_place() {
    let mut s = open(4, 999, false);
    s.apply(Input::Hover(1));
    assert_eq!(
        s.apply(Input::ListChanged(vec![10, 30, 40])),
        Outcome::Redraw
    );
    assert_eq!(s.selected(), 1, "window 30 took the slot");
    // The last card goes while selected: the nearest is the new last.
    s.apply(Input::Hover(2));
    assert_eq!(s.apply(Input::ListChanged(vec![10, 30])), Outcome::Redraw);
    assert_eq!(s.selected(), 1);
}

#[test]
fn a_list_that_did_not_change_is_nothing() {
    let mut s = open(3, 10, false);
    assert_eq!(s.apply(Input::ListChanged(list(3))), Outcome::Nothing);
}

#[test]
fn an_empty_list_cancels() {
    let mut s = open(3, 10, false);
    assert_eq!(s.apply(Input::ListChanged(Vec::new())), Outcome::Cancel);
    assert!(s.is_done());
}

#[test]
fn an_open_older_than_the_hooks_wait_is_stale_but_still_taken() {
    assert_eq!(admit(0, 3), Opening::Go);
    assert_eq!(admit(STALE_MS, 3), Opening::Go);
    assert_eq!(admit(STALE_MS + 1, 3), Opening::Stale);
    // A stale open is stale whatever the list is.
    assert_eq!(admit(STALE_MS + 1, 0), Opening::Stale);
    assert_eq!(admit(10, 0), Opening::Empty);
}
