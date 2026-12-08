use super::*;
use crate::view::Section;

fn power_of(key: &str) -> Option<Power> {
    Some(match key {
        "act:lock" => Power::Lock,
        "act:sleep" => Power::Sleep,
        "act:signout" => Power::SignOut,
        "act:restart" => Power::Restart,
        "act:shutdown" => Power::ShutDown,
        "act:update-restart" => Power::UpdateRestart,
        "act:update-shutdown" => Power::UpdateShutDown,
        _ => return None,
    })
}

fn row(section: Section, kind: Kind, key: &str) -> Row {
    Row {
        section,
        key: key.to_string(),
        kind,
        title: key.to_string(),
        detail: String::new(),
        icon: None,
        armed: false,
    }
}

fn app(i: usize) -> Row {
    row(Section::Apps, Kind::App, &format!("app:{i}"))
}

fn act(key: &str) -> Row {
    row(Section::Actions, Kind::Action, key)
}

/// Top hit, two apps, a setting, an action.
fn query_rows() -> Vec<Row> {
    vec![
        row(Section::TopHit, Kind::App, "app:top"),
        app(1),
        app(2),
        row(Section::Settings, Kind::Setting, "set:x"),
        act("act:lock"),
    ]
}

fn recent(n: usize) -> Vec<Row> {
    (0..n)
        .map(|i| row(Section::Recent, Kind::Recent, &format!("file:{i}")))
        .collect()
}

fn nav(rows: &[Row], tiles: usize, query_empty: bool) -> Nav {
    let mut n = Nav::new(power_of);
    n.reset(rows, tiles, query_empty);
    n
}

const FIELD: Focus = Focus::Field;

#[test]
fn reset_selects_the_top_hit_for_a_query_and_the_field_when_empty() {
    let rows = query_rows();
    assert_eq!(nav(&rows, 0, false).focus(), Some(Focus::Row(0)));
    assert_eq!(nav(&recent(3), 4, true).focus(), Some(FIELD));
    assert_eq!(
        nav(&[], 0, false).focus(),
        Some(FIELD),
        "a query with no result"
    );
    assert_eq!(Nav::new(power_of).focus(), None);
}

#[test]
fn query_down_and_up_cross_sections_and_stop_at_the_ends() {
    let rows = query_rows();
    let mut n = nav(&rows, 0, false);
    for want in 1..5 {
        assert_eq!(n.step(Move::Down, &rows, 0, 8), Focus::Row(want));
    }
    assert_eq!(n.step(Move::Down, &rows, 0, 8), Focus::Row(4), "no wrap");
    for want in (0..4).rev() {
        assert_eq!(n.step(Move::Up, &rows, 0, 8), Focus::Row(want));
    }
    assert_eq!(
        n.step(Move::Up, &rows, 0, 8),
        Focus::Row(0),
        "Up from the top hit stays in the list"
    );
}

#[test]
fn query_ignores_the_pinned_tiles() {
    let rows = query_rows();
    let mut n = nav(&rows, 12, false);
    assert_eq!(
        n.step(Move::Tab { back: false }, &rows, 12, 8),
        Focus::Row(1),
        "no grid stop in a query"
    );
    n.select(FIELD);
    assert_eq!(
        n.step(Move::Down, &rows, 12, 8),
        Focus::Row(0),
        "Down from the field enters the list"
    );
}

#[test]
fn empty_query_down_goes_into_the_grid_then_recent_rows() {
    let rows = recent(3);
    let mut n = nav(&rows, 12, true);
    assert_eq!(n.step(Move::Down, &rows, 12, 8), Focus::Tile(0));
    assert_eq!(n.step(Move::Down, &rows, 12, 8), Focus::Tile(6));
    assert_eq!(n.step(Move::Down, &rows, 12, 8), Focus::Row(0));
    assert_eq!(n.step(Move::Down, &rows, 12, 8), Focus::Row(1));
    assert_eq!(n.step(Move::Up, &rows, 12, 8), Focus::Row(0));
    assert_eq!(
        n.step(Move::Up, &rows, 12, 8),
        Focus::Tile(11),
        "back into the grid"
    );
    assert_eq!(n.step(Move::Up, &rows, 12, 8), Focus::Tile(5));
    assert_eq!(
        n.step(Move::Up, &rows, 12, 8),
        FIELD,
        "Up from the first grid row returns to the field"
    );
}

#[test]
fn empty_query_without_pins_goes_straight_to_recent() {
    let rows = recent(2);
    let mut n = nav(&rows, 0, true);
    assert_eq!(n.step(Move::Down, &rows, 0, 8), Focus::Row(0));
    assert_eq!(n.step(Move::Up, &rows, 0, 8), FIELD);
}

#[test]
fn empty_query_with_nothing_stays_on_the_field() {
    let mut n = nav(&[], 0, true);
    assert_eq!(n.step(Move::Down, &[], 0, 8), FIELD);
    assert_eq!(n.step(Move::Up, &[], 0, 8), FIELD);
}

#[test]
fn grid_down_from_a_short_last_row_lands_on_the_last_tile() {
    let rows = recent(1);
    let mut n = nav(&rows, 8, true);
    n.select(Focus::Tile(4));
    assert_eq!(n.step(Move::Down, &rows, 8, 8), Focus::Tile(7));
    assert_eq!(n.step(Move::Down, &rows, 8, 8), Focus::Row(0));
}

#[test]
fn grid_left_and_right_walk_the_tiles_and_clamp() {
    let rows = recent(1);
    let mut n = nav(&rows, 8, true);
    n.select(Focus::Tile(5));
    assert!(n.in_grid());
    assert_eq!(
        n.step(Move::Right, &rows, 8, 8),
        Focus::Tile(6),
        "on to the next grid row"
    );
    assert_eq!(n.step(Move::Left, &rows, 8, 8), Focus::Tile(5));
    n.select(Focus::Tile(7));
    assert_eq!(n.step(Move::Right, &rows, 8, 8), Focus::Tile(7));
    n.select(Focus::Tile(0));
    assert_eq!(n.step(Move::Left, &rows, 8, 8), Focus::Tile(0));
}

#[test]
fn left_and_right_leave_rows_and_the_field_alone() {
    let rows = query_rows();
    let mut n = nav(&rows, 0, false);
    assert_eq!(n.step(Move::Left, &rows, 0, 8), Focus::Row(0));
    assert_eq!(n.step(Move::Right, &rows, 0, 8), Focus::Row(0));
    assert!(!n.in_grid());
    let mut n = nav(&[], 0, true);
    assert_eq!(n.step(Move::Right, &[], 0, 8), FIELD);
}

#[test]
fn page_moves_by_the_visible_rows_and_clamps() {
    let rows: Vec<Row> = (0..20).map(app).collect();
    let mut n = nav(&rows, 0, false);
    assert_eq!(n.step(Move::PageDown, &rows, 0, 7), Focus::Row(7));
    assert_eq!(n.step(Move::PageDown, &rows, 0, 7), Focus::Row(14));
    assert_eq!(n.step(Move::PageDown, &rows, 0, 7), Focus::Row(19));
    assert_eq!(n.step(Move::PageUp, &rows, 0, 7), Focus::Row(12));
    assert_eq!(
        n.step(Move::PageUp, &rows, 0, 0),
        Focus::Row(11),
        "a page of 0 counts as 1"
    );
    n.select(Focus::Row(2));
    assert_eq!(n.step(Move::PageUp, &rows, 0, 7), Focus::Row(0));
}

#[test]
fn home_and_end_go_to_the_first_and_last_item_of_the_area() {
    let rows: Vec<Row> = (0..5).map(app).collect();
    let mut n = nav(&rows, 0, false);
    assert_eq!(n.step(Move::End, &rows, 0, 8), Focus::Row(4));
    assert_eq!(n.step(Move::Home, &rows, 0, 8), Focus::Row(0));
    let rows = recent(1);
    let mut n = nav(&rows, 9, true);
    n.select(Focus::Tile(3));
    assert_eq!(n.step(Move::End, &rows, 9, 8), Focus::Tile(8));
    assert_eq!(n.step(Move::Home, &rows, 9, 8), Focus::Tile(0));
}

#[test]
fn tab_goes_through_the_sections_then_the_footer_then_wraps() {
    let rows = query_rows();
    let tab = Move::Tab { back: false };
    let mut n = nav(&rows, 0, false);
    assert_eq!(n.step(tab, &rows, 0, 8), Focus::Row(1), "first row of Apps");
    assert_eq!(
        n.step(tab, &rows, 0, 8),
        Focus::Row(3),
        "first row of Settings"
    );
    assert_eq!(
        n.step(tab, &rows, 0, 8),
        Focus::Row(4),
        "first row of Actions"
    );
    assert_eq!(n.step(tab, &rows, 0, 8), Focus::Footer(FooterItem::Account));
    assert_eq!(
        n.step(tab, &rows, 0, 8),
        Focus::Footer(FooterItem::WindowsStart)
    );
    assert_eq!(n.step(tab, &rows, 0, 8), Focus::Footer(FooterItem::Power));
    assert_eq!(
        n.step(tab, &rows, 0, 8),
        Focus::Row(0),
        "wraps to the top hit"
    );
}

#[test]
fn shift_tab_goes_back_and_from_inside_a_section_to_the_previous_one() {
    let rows = query_rows();
    let back = Move::Tab { back: true };
    let mut n = nav(&rows, 0, false);
    assert_eq!(
        n.step(back, &rows, 0, 8),
        Focus::Footer(FooterItem::Power),
        "wraps to the end"
    );
    assert_eq!(
        n.step(back, &rows, 0, 8),
        Focus::Footer(FooterItem::WindowsStart)
    );
    assert_eq!(
        n.step(back, &rows, 0, 8),
        Focus::Footer(FooterItem::Account)
    );
    assert_eq!(n.step(back, &rows, 0, 8), Focus::Row(4));
    n.select(Focus::Row(2));
    assert_eq!(
        n.step(back, &rows, 0, 8),
        Focus::Row(1),
        "start of the section it is in"
    );
    assert_eq!(n.step(back, &rows, 0, 8), Focus::Row(0));
}

#[test]
fn empty_query_tab_goes_field_grid_recent_footer() {
    let rows = recent(3);
    let tab = Move::Tab { back: false };
    let mut n = nav(&rows, 6, true);
    assert_eq!(n.step(tab, &rows, 6, 8), Focus::Tile(0));
    assert_eq!(n.step(tab, &rows, 6, 8), Focus::Row(0));
    assert_eq!(n.step(tab, &rows, 6, 8), Focus::Footer(FooterItem::Account));
    assert_eq!(
        n.step(tab, &rows, 6, 8),
        Focus::Footer(FooterItem::WindowsStart)
    );
    assert_eq!(n.step(tab, &rows, 6, 8), Focus::Footer(FooterItem::Power));
    assert_eq!(n.step(tab, &rows, 6, 8), FIELD);
    let back = Move::Tab { back: true };
    assert_eq!(n.step(back, &rows, 6, 8), Focus::Footer(FooterItem::Power));
}

#[test]
fn footer_items_walk_with_left_and_right_and_up_leaves_the_footer() {
    let rows = query_rows();
    let mut n = nav(&rows, 0, false);
    n.select(Focus::Footer(FooterItem::Account));
    assert_eq!(
        n.step(Move::Right, &rows, 0, 8),
        Focus::Footer(FooterItem::WindowsStart)
    );
    assert_eq!(
        n.step(Move::Right, &rows, 0, 8),
        Focus::Footer(FooterItem::Power)
    );
    assert_eq!(
        n.step(Move::Right, &rows, 0, 8),
        Focus::Footer(FooterItem::Power)
    );
    assert_eq!(
        n.step(Move::Left, &rows, 0, 8),
        Focus::Footer(FooterItem::WindowsStart)
    );
    assert_eq!(
        n.step(Move::Down, &rows, 0, 8),
        Focus::Footer(FooterItem::WindowsStart)
    );
    assert_eq!(n.step(Move::Up, &rows, 0, 8), Focus::Row(4));
}

#[test]
fn a_stale_selection_is_clamped_to_the_rows_that_exist() {
    let rows = query_rows();
    let mut n = nav(&rows, 0, false);
    n.select(Focus::Row(40));
    assert_eq!(n.step(Move::Up, &rows, 0, 8), Focus::Row(3));
    n.select(Focus::Row(2));
    assert_eq!(n.step(Move::Down, &[], 0, 8), FIELD);
}

#[test]
fn enter_acts_on_rows_tiles_and_footer_items() {
    let rows = query_rows();
    let mut n = nav(&rows, 0, false);
    assert_eq!(n.enter(&rows, 0), EnterResult::Act, "the top hit");
    n.select(Focus::Row(3));
    assert_eq!(n.enter(&rows, 0), EnterResult::Act);
    n.select(Focus::Tile(0));
    assert_eq!(n.enter(&rows, 0), EnterResult::Act);
    n.select(Focus::Footer(FooterItem::Power));
    assert_eq!(n.enter(&rows, 0), EnterResult::Act);
}

#[test]
fn enter_with_the_field_selected_opens_the_top_hit_only_for_a_query() {
    let rows = query_rows();
    let mut n = nav(&rows, 0, false);
    n.select(FIELD);
    assert_eq!(n.enter(&rows, 0), EnterResult::Act);
    assert_eq!(n.focus(), Some(Focus::Row(0)));
    let mut n = nav(&recent(2), 3, true);
    assert_eq!(n.enter(&recent(2), 0), EnterResult::Nothing);
    let mut n = nav(&[], 0, false);
    assert_eq!(n.enter(&[], 0), EnterResult::Nothing, "no result");
}

#[test]
fn enter_on_a_stale_row_does_nothing() {
    let mut n = nav(&query_rows(), 0, false);
    n.select(Focus::Row(9));
    assert_eq!(n.enter(&query_rows(), 0), EnterResult::Nothing);
}

#[test]
fn sign_out_restart_shut_down_and_both_update_rows_arm_first() {
    for key in [
        "act:signout",
        "act:restart",
        "act:shutdown",
        "act:update-restart",
        "act:update-shutdown",
    ] {
        let rows = vec![act(key)];
        let mut n = nav(&rows, 0, false);
        assert_eq!(n.enter(&rows, 1_000), EnterResult::Armed, "{key}");
        assert_eq!(n.armed_row(), Some(0), "{key}");
        assert_eq!(n.enter(&rows, 1_500), EnterResult::Act, "{key}");
        assert_eq!(n.armed_row(), None, "{key}");
        assert_eq!(
            n.enter(&rows, 2_000),
            EnterResult::Armed,
            "{key}: arms again after acting"
        );
    }
}

#[test]
fn lock_and_sleep_never_arm() {
    for key in ["act:lock", "act:sleep"] {
        let rows = vec![act(key)];
        let mut n = nav(&rows, 0, false);
        assert_eq!(n.enter(&rows, 0), EnterResult::Act, "{key}");
        assert_eq!(n.armed_row(), None, "{key}");
    }
}

#[test]
fn only_action_rows_arm() {
    let rows = vec![row(Section::Apps, Kind::App, "act:restart")];
    let mut n = nav(&rows, 0, false);
    assert_eq!(n.enter(&rows, 0), EnterResult::Act);
}

#[test]
fn any_other_key_disarms() {
    let rows = vec![act("act:shutdown"), app(1)];
    let mut n = nav(&rows, 0, false);
    n.enter(&rows, 0);
    assert!(n.disarm());
    assert!(!n.disarm(), "already disarmed");
    assert_eq!(
        n.enter(&rows, 10),
        EnterResult::Armed,
        "a fresh first Enter"
    );
}

#[test]
fn moving_the_selection_disarms_and_staying_does_not() {
    let rows = vec![act("act:shutdown"), app(1)];
    let mut n = nav(&rows, 0, false);
    n.enter(&rows, 0);
    assert_eq!(n.step(Move::Up, &rows, 0, 8), Focus::Row(0), "no move");
    assert_eq!(n.armed_row(), Some(0));
    n.step(Move::Down, &rows, 0, 8);
    assert_eq!(n.armed_row(), None);
    n.step(Move::Up, &rows, 0, 8);
    assert_eq!(n.enter(&rows, 0), EnterResult::Armed);
    n.select(Focus::Row(0));
    assert_eq!(n.armed_row(), Some(0), "selecting the same row keeps it");
    n.select(Focus::Row(1));
    assert_eq!(n.armed_row(), None);
}

#[test]
fn the_arming_ends_after_three_seconds() {
    let rows = vec![act("act:restart")];
    let mut n = nav(&rows, 0, false);
    n.enter(&rows, 5_000);
    assert!(!n.tick(7_999));
    assert_eq!(n.armed_row(), Some(0));
    assert!(n.tick(8_000));
    assert_eq!(n.armed_row(), None);
    assert!(!n.tick(9_000), "nothing left to end");
}

#[test]
fn a_late_second_enter_arms_again_instead_of_acting() {
    let rows = vec![act("act:restart")];
    let mut n = nav(&rows, 0, false);
    n.enter(&rows, 0);
    assert_eq!(n.enter(&rows, 3_000), EnterResult::Armed);
    assert_eq!(n.enter(&rows, 3_100), EnterResult::Act);
}

#[test]
fn reset_ends_the_arming() {
    let rows = vec![act("act:restart")];
    let mut n = nav(&rows, 0, false);
    n.enter(&rows, 0);
    n.reset(&rows, 0, false);
    assert_eq!(n.armed_row(), None);
    assert_eq!(n.enter(&rows, 1), EnterResult::Armed);
}

#[test]
fn esc_clears_a_query_first_and_closes_second() {
    let rows = vec![act("act:restart")];
    let mut n = nav(&rows, 0, false);
    assert_eq!(n.esc(false), EscResult::ClearQuery);
    n.reset(&[], 0, true);
    assert_eq!(n.esc(true), EscResult::Close);
}

#[test]
fn esc_ends_the_arming() {
    let rows = vec![act("act:restart")];
    let mut n = nav(&rows, 0, false);
    n.enter(&rows, 0);
    assert_eq!(n.esc(false), EscResult::ClearQuery);
    assert_eq!(n.armed_row(), None);
}
