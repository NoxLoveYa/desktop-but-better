use super::*;

/// 0 "New window" (n) | 1 header | 2 "Minimise" (m) | 3 separator | 4 "Hide" disabled | 5 "More" -> [10 "Alpha",
/// separator, 11 "Beta", 12 "Gamma" -> [20 "Deep"]] | 6 "Quit" (q).
fn nav() -> Nav {
    let model = MenuModel::new(vec![
        Row::item(1, "New window"),
        Row::header("Finder"),
        Row::item(2, "Minimise"),
        Row::Separator,
        Row::item(3, "Hide").disabled(),
        Row::submenu(
            "More",
            vec![
                Row::item(10, "Alpha"),
                Row::Separator,
                Row::item(11, "Beta"),
                Row::submenu("Gamma", vec![Row::item(20, "Deep")]),
            ],
        ),
        Row::item(4, "Quit"),
    ])
    .with_access_keys();
    Nav::new(model)
}

#[test]
fn down_and_up_skip_what_cannot_be_selected_and_wrap() {
    let mut n = nav();
    assert_eq!(n.key(Key::Down), Out::Changed);
    assert_eq!(n.selected(0), Some(0));
    n.key(Key::Down);
    assert_eq!(n.selected(0), Some(2), "the header is skipped");
    n.key(Key::Down);
    assert_eq!(
        n.selected(0),
        Some(5),
        "the separator and the disabled row are skipped"
    );
    n.key(Key::Down);
    assert_eq!(n.selected(0), Some(6));
    n.key(Key::Down);
    assert_eq!(n.selected(0), Some(0), "wraps to the top");
    n.key(Key::Up);
    assert_eq!(n.selected(0), Some(6), "wraps to the bottom");
}

#[test]
fn up_from_nothing_selects_the_last_row_and_home_and_end_jump() {
    let mut n = nav();
    n.key(Key::Up);
    assert_eq!(n.selected(0), Some(6));
    n.key(Key::Home);
    assert_eq!(n.selected(0), Some(0));
    assert_eq!(n.key(Key::Home), Out::Idle, "already there");
    n.key(Key::End);
    assert_eq!(n.selected(0), Some(6));
}

#[test]
fn an_empty_or_disabled_menu_has_nothing_to_select() {
    let mut n = Nav::new(MenuModel::new(vec![
        Row::header("x"),
        Row::item(1, "a").disabled(),
    ]));
    assert_eq!(n.key(Key::Down), Out::Idle);
    assert_eq!(n.key(Key::Enter), Out::Idle);
    assert_eq!(n.key(Key::Escape), Out::Close);
}

#[test]
fn enter_and_space_pick_the_selected_item() {
    let mut n = nav();
    n.key(Key::Down);
    assert_eq!(n.key(Key::Enter), Out::Pick(1));
    n.key(Key::Down);
    assert_eq!(n.key(Key::Space), Out::Pick(2));
    let mut none = nav();
    assert_eq!(none.key(Key::Enter), Out::Idle, "nothing selected");
}

#[test]
fn right_opens_a_submenu_on_its_first_row_and_left_closes_it() {
    let mut n = nav();
    n.key(Key::End);
    n.key(Key::Up); // More
    assert_eq!(n.selected(0), Some(5));
    assert_eq!(n.key(Key::Right), Out::Changed);
    assert_eq!(n.depth(), 2);
    assert_eq!(n.selected(1), Some(0), "Alpha");
    // The keyboard now works on the submenu.
    n.key(Key::Down);
    assert_eq!(n.selected(1), Some(2), "Beta, past the separator");
    assert_eq!(n.key(Key::Left), Out::Changed);
    assert_eq!(
        (n.depth(), n.selected(0)),
        (1, Some(5)),
        "the opener stays selected"
    );
    assert_eq!(n.key(Key::Left), Out::Idle, "nothing to close on the root");
}

#[test]
fn right_does_nothing_on_a_plain_item_or_a_disabled_submenu() {
    let mut n = nav();
    n.key(Key::Down);
    assert_eq!(n.key(Key::Right), Out::Idle);
    let mut d = Nav::new(MenuModel::new(vec![Row::submenu(
        "S",
        vec![Row::item(1, "x")],
    )
    .disabled()]));
    d.key(Key::Down);
    assert_eq!(
        d.selected(0),
        None,
        "a disabled submenu row is not selectable"
    );
    assert_eq!(d.key(Key::Right), Out::Idle);
}

#[test]
fn enter_on_a_submenu_row_opens_it_instead_of_picking() {
    let mut n = nav();
    n.key(Key::End);
    n.key(Key::Up);
    assert_eq!(n.key(Key::Enter), Out::Changed);
    assert_eq!(n.depth(), 2);
    n.key(Key::End);
    assert_eq!(n.selected(1), Some(3), "Gamma");
    assert_eq!(n.key(Key::Right), Out::Changed);
    assert_eq!(n.depth(), 3);
    assert_eq!(n.key(Key::Enter), Out::Pick(20));
}

#[test]
fn escape_closes_one_level_at_a_time_then_the_menu() {
    let mut n = nav();
    n.key(Key::End);
    n.key(Key::Up);
    n.key(Key::Right);
    n.key(Key::End);
    n.key(Key::Right);
    assert_eq!(n.depth(), 3);
    assert_eq!(n.key(Key::Escape), Out::Changed);
    assert_eq!(n.depth(), 2);
    assert_eq!(n.key(Key::Escape), Out::Changed);
    assert_eq!(n.depth(), 1);
    assert_eq!(n.key(Key::Escape), Out::Close);
}

#[test]
fn access_keys_pick_one_match_and_cycle_several() {
    let mut n = nav();
    assert_eq!(n.char('n'), Out::Pick(1), "case does not matter");
    assert_eq!(n.char('Q'), Out::Pick(4));
    assert_eq!(n.char('z'), Out::Idle);
    // "Hide" is disabled: its key never matches.
    assert_eq!(n.char('h'), Out::Idle);
    // A submenu's key opens it.
    assert_eq!(
        n.char('o'),
        Out::Changed,
        "More: m is taken by Minimise, the o is its key"
    );
    assert_eq!(n.depth(), 2);
    assert_eq!(n.char('b'), Out::Pick(11));
}

#[test]
fn two_rows_with_one_key_cycle_instead_of_picking() {
    let model = MenuModel::new(vec![
        Row::item(1, "Open").with_access_key('o'),
        Row::item(2, "Other").with_access_key('o'),
        Row::item(3, "Save").with_access_key('s'),
    ]);
    let mut n = Nav::new(model);
    assert_eq!(n.char('o'), Out::Changed);
    assert_eq!(n.selected(0), Some(0));
    assert_eq!(n.char('o'), Out::Changed);
    assert_eq!(n.selected(0), Some(1));
    assert_eq!(n.char('o'), Out::Changed);
    assert_eq!(n.selected(0), Some(0), "wraps");
    assert_eq!(n.char('s'), Out::Pick(3));
}

#[test]
fn hover_selects_and_a_submenu_row_waits_for_the_delay() {
    let mut n = nav();
    assert_eq!(n.hover(0, Some(2)), Out::Changed);
    assert_eq!(n.hover(0, Some(2)), Out::Idle, "the same row again");
    assert_eq!(n.timer(), Timer::Keep, "a plain row arms nothing");
    assert_eq!(n.hover(0, Some(5)), Out::Changed);
    assert_eq!(n.pending(), Some(Pending { level: 0, row: 5 }));
    assert_eq!(n.timer(), Timer::Arm);
    assert_eq!(n.hover(0, Some(5)), Out::Idle);
    assert_eq!(
        n.timer(),
        Timer::Keep,
        "the same hover does not restart the timer"
    );
    assert_eq!(n.depth(), 1, "not open yet");
    assert_eq!(n.fire_pending(), Out::Changed);
    assert_eq!(n.depth(), 2);
    assert_eq!(n.selected(1), None, "the mouse way in selects nothing");
    assert_eq!(n.timer(), Timer::Keep, "the timer that fired is gone");
}

#[test]
fn leaving_a_submenu_row_before_the_delay_cancels_it() {
    let mut n = nav();
    n.hover(0, Some(5));
    n.timer();
    n.hover(0, Some(6));
    assert_eq!(n.pending(), None);
    assert_eq!(n.timer(), Timer::Cancel);
    assert_eq!(n.fire_pending(), Out::Idle);
    assert_eq!(n.depth(), 1);
}

#[test]
fn crossing_another_row_on_the_way_to_the_submenu_does_not_close_it() {
    let mut n = nav();
    n.hover(0, Some(5));
    n.fire_pending();
    assert_eq!(n.depth(), 2);
    // The pointer touches "Quit" for a moment: a close is pending, nothing has closed.
    n.hover(0, Some(6));
    assert_eq!(n.pending(), Some(Pending { level: 0, row: 6 }));
    assert_eq!(n.depth(), 2);
    // It reaches the submenu before the delay: the pending close is dropped, the opener is lit again.
    assert_eq!(n.hover(1, Some(0)), Out::Changed);
    assert_eq!(n.pending(), None);
    assert_eq!(
        (n.selected(0), n.selected(1), n.depth()),
        (Some(5), Some(0), 2)
    );
}

#[test]
fn resting_on_another_row_closes_the_submenu_after_the_delay() {
    let mut n = nav();
    n.hover(0, Some(5));
    n.fire_pending();
    n.hover(0, Some(6));
    assert_eq!(n.fire_pending(), Out::Changed);
    assert_eq!(n.depth(), 1);
    assert_eq!(n.selected(0), Some(6));
}

#[test]
fn hovering_a_deeper_submenu_row_opens_a_third_level() {
    let mut n = nav();
    n.hover(0, Some(5));
    n.fire_pending();
    n.hover(1, Some(3));
    assert_eq!(n.pending(), Some(Pending { level: 1, row: 3 }));
    n.fire_pending();
    assert_eq!(n.depth(), 3);
    assert_eq!(n.rows(2).len(), 1);
}

#[test]
fn clicks_pick_items_open_submenus_and_ignore_the_rest() {
    let mut n = nav();
    assert_eq!(n.click(0, 0), Out::Pick(1));
    assert_eq!(n.click(0, 1), Out::Idle, "a header");
    assert_eq!(n.click(0, 3), Out::Idle, "a separator");
    assert_eq!(n.click(0, 4), Out::Idle, "a disabled row");
    assert_eq!(n.click(0, 99), Out::Idle);
    assert_eq!(n.click(3, 0), Out::Idle, "a level that is not open");
    assert_eq!(n.click(0, 5), Out::Changed);
    assert_eq!(n.depth(), 2);
    assert_eq!(n.click(0, 5), Out::Idle, "the submenu is open already");
    assert_eq!(n.depth(), 2);
    assert_eq!(n.click(1, 2), Out::Pick(11));
}

#[test]
fn clicking_another_row_closes_an_open_submenu() {
    let mut n = nav();
    n.click(0, 5);
    assert_eq!(n.click(0, 6), Out::Pick(4));
    assert_eq!(n.depth(), 1);
}

#[test]
fn the_pointer_leaving_the_menu_clears_the_deepest_selection() {
    let mut n = nav();
    n.hover(0, Some(2));
    assert_eq!(n.hover_none(), Out::Changed);
    assert_eq!(n.selected(0), None);
    assert_eq!(n.hover_none(), Out::Idle);
}

#[test]
fn a_stale_hover_on_a_closed_level_is_ignored() {
    let mut n = nav();
    assert_eq!(n.hover(2, Some(0)), Out::Idle);
    assert_eq!(n.rows(2), &[] as &[Row]);
}
