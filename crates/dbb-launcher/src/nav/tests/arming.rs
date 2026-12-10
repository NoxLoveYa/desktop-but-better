use super::*;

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
        assert_eq!(n.armed_row(&rows), Some(0), "{key}");
        assert_eq!(n.enter(&rows, 1_500), EnterResult::Act, "{key}");
        assert_eq!(n.armed_row(&rows), None, "{key}");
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
        assert_eq!(n.armed_row(&rows), None, "{key}");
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
fn any_step_disarms_even_without_a_move_and_selecting_the_same_row_keeps_it() {
    let rows = vec![act("act:shutdown"), app(1)];
    let mut n = nav(&rows, 0, false);
    n.enter(&rows, 0);
    assert_eq!(n.step(Move::Up, &rows, 0, 8), Focus::Row(0), "no move");
    assert_eq!(
        n.armed_row(&rows),
        None,
        "a key that moves nothing still disarms"
    );
    assert_eq!(n.enter(&rows, 0), EnterResult::Armed);
    n.step(Move::Left, &rows, 0, 8);
    assert_eq!(
        n.armed_row(&rows),
        None,
        "so does a key that belongs to the caret"
    );
    assert_eq!(n.enter(&rows, 0), EnterResult::Armed);
    n.select(Focus::Row(0));
    assert_eq!(
        n.armed_row(&rows),
        Some(0),
        "mouse hover on the same row keeps it"
    );
    n.select(Focus::Row(1));
    assert_eq!(n.armed_row(&rows), None);
}

#[test]
fn a_row_inserted_above_the_armed_one_never_lets_the_second_enter_act_on_another_row() {
    let before = vec![app(1), app(2), act("act:shutdown")];
    let mut n = nav(&before, 0, false);
    n.select(Focus::Row(2));
    assert_eq!(n.enter(&before, 0), EnterResult::Armed);
    // The late Control Panel or file rows arrive above, without a reset: index 2 is now another power row.
    let after = vec![app(1), app(2), act("act:restart"), act("act:shutdown")];
    assert_eq!(n.armed_row(&after), Some(3), "found by key");
    assert_eq!(
        n.enter(&after, 500),
        EnterResult::Armed,
        "not Act on the restart row"
    );
    assert_eq!(n.armed_row(&after), Some(2));
}

#[test]
fn the_arming_follows_its_row_when_rows_change() {
    let before = vec![app(1), app(2), act("act:shutdown")];
    let mut n = nav(&before, 0, false);
    n.select(Focus::Row(2));
    n.enter(&before, 0);
    let after = vec![app(1), app(2), act("act:restart"), act("act:shutdown")];
    n.rows_changed(&after, 0);
    assert_eq!(n.focus(), Some(Focus::Row(3)));
    assert_eq!(n.armed_row(&after), Some(3));
    assert_eq!(n.enter(&after, 500), EnterResult::Act);
}

#[test]
fn removing_the_armed_row_drops_the_arming() {
    let before = vec![app(1), app(2), act("act:shutdown")];
    let mut n = nav(&before, 0, false);
    n.select(Focus::Row(2));
    n.enter(&before, 0);
    let after = vec![app(1), app(2)];
    n.rows_changed(&after, 0);
    assert_eq!(n.armed_row(&after), None);
    assert_eq!(n.focus(), Some(Focus::Row(1)), "clamped");
    assert!(!n.tick(10_000), "nothing is left to time out");
    // The row comes back: it must be armed afresh.
    n.select(Focus::Row(2));
    assert_eq!(n.enter(&before, 20), EnterResult::Armed);
}

#[test]
fn the_arming_ends_after_three_seconds() {
    let rows = vec![act("act:restart")];
    let mut n = nav(&rows, 0, false);
    n.enter(&rows, 5_000);
    assert!(!n.tick(7_999));
    assert_eq!(n.armed_row(&rows), Some(0));
    assert!(n.tick(8_000));
    assert_eq!(n.armed_row(&rows), None);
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
    assert_eq!(n.armed_row(&rows), None);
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
    assert_eq!(n.armed_row(&rows), None);
}

#[test]
fn a_program_row_arms_first_and_the_second_enter_acts() {
    let rows = vec![row(Section::Processes, Kind::Process, "proc:c:\\x.exe")];
    let mut n = nav(&rows, 0, false);
    assert_eq!(n.enter(&rows, 1_000), EnterResult::Armed);
    assert_eq!(n.enter(&rows, 1_700), EnterResult::Act);
}

#[test]
fn without_a_default_selection_a_query_selects_nothing_and_enter_does_nothing() {
    let rows = vec![row(Section::Run, Kind::Command, "run:h:0"), app(1)];
    let mut n = Nav::new(power_of);
    n.set_default_selection(false);
    n.reset(&rows, 0, false);
    assert_eq!(n.focus(), Some(Focus::Field));
    assert_eq!(n.enter_row(&rows), None);
    assert_eq!(n.enter(&rows, 0), EnterResult::Nothing);
    assert_eq!(n.focus(), Some(Focus::Field));
    n.step(Move::Down, &rows, 0, 8);
    assert_eq!(n.enter_row(&rows), Some(0), "an explicit move selects");
    n.set_default_selection(true);
    n.reset(&rows, 0, false);
    assert_eq!(n.enter_row(&rows), Some(0));
}
