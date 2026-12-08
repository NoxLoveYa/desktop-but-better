//! The confirm delay of a second Enter or click, the refusal row's arming, a vanished armed row, and the keys and
//! calls that must leave an arming alone.

use super::*;
use crate::nav::ARM_MS;
use crate::view::FooterItem;

fn updates() -> Session {
    session_with(
        base_entries(),
        Facts {
            updates_pending: true,
            file_search: false,
            ..facts()
        },
    )
}

fn no_updates() -> Facts {
    Facts {
        updates_pending: false,
        file_search: false,
        ..facts()
    }
}

/// "update": the two update rows, then an app. "Update and restart" is selected and armed.
fn armed_update_row() -> Session {
    let mut entries = base_entries();
    entries.push(app("app:updater", "Updater Tool", None));
    let mut s = session_with(
        entries,
        Facts {
            updates_pending: true,
            file_search: false,
            ..facts()
        },
    );
    type_text(&mut s, "updat");
    let i = s
        .view()
        .rows
        .iter()
        .position(|r| r.key == "act:update-restart")
        .expect("the update row");
    s.hover(Some(Focus::Row(i)));
    press_at(&mut s, VK_RETURN, T0);
    assert!(s.view().rows[i].armed, "{:?}", keys(s.view()));
    s
}

#[test]
fn an_enter_after_the_reopen_only_arms_and_a_second_one_forces() {
    let (mut s, _) = session().with_refusal(Power::Restart, Refusal::OthersSignedIn, T0);
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert!(o.intents.is_empty() && o.forced_power.is_none() && !o.close);
    assert!(s.view().rows[0].armed, "the first Enter arms");
    let o = press_at(&mut s, VK_RETURN, T0 + 1_100);
    assert!(
        o.forced_power.is_none() && !o.close,
        "inside the confirm delay"
    );
    let o = press_at(&mut s, VK_RETURN, T0 + 1_400);
    assert_eq!(o.forced_power, Some(Power::Restart));
    assert!(o.intents.is_empty() && o.close);
}

#[test]
fn a_plain_power_row_ignores_an_enter_inside_the_confirm_delay() {
    let mut s = session_without_files();
    type_text(&mut s, "restart");
    assert!(press_at(&mut s, VK_RETURN, T0).intents.is_empty());
    let o = press_at(&mut s, VK_RETURN, T0 + 100);
    assert!(o.intents.is_empty() && !o.close && !o.redraw);
    assert!(s.view().rows[0].armed);
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert_eq!(o.intents, vec![power_intent(Power::Restart)]);
    assert!(o.close);
}

#[test]
fn the_confirm_delay_follows_the_users_double_click_time() {
    for enter in [false, true] {
        let mut s = session_without_files();
        s.set_double_click_ms(1_000);
        type_text(&mut s, "restart");
        let confirm = |s: &mut Session, t: u64| {
            if enter {
                press_at(s, VK_RETURN, t)
            } else {
                s.click(Focus::Row(0), false, t)
            }
        };
        assert!(confirm(&mut s, T0).intents.is_empty(), "arms");
        for t in [100, 700, 1_099] {
            let o = confirm(&mut s, T0 + t);
            assert!(o.intents.is_empty() && !o.close, "enter {enter}: +{t} ms");
        }
        let o = confirm(&mut s, T0 + 1_100);
        assert_eq!(o.intents, vec![power_intent(Power::Restart)], "{enter}");
    }
}

#[test]
fn a_very_long_double_click_time_is_capped_inside_the_arming_window() {
    let mut s = session_without_files();
    s.set_double_click_ms(5_000);
    type_text(&mut s, "restart");
    press_at(&mut s, VK_RETURN, T0);
    let o = press_at(&mut s, VK_RETURN, T0 + 1_500);
    assert!(o.intents.is_empty() && !o.close, "inside the capped delay");
    let o = press_at(&mut s, VK_RETURN, T0 + 2_100);
    assert_eq!(o.intents, vec![power_intent(Power::Restart)]);
}

#[test]
fn hovering_another_row_ends_the_ignored_enter_of_a_vanished_armed_row() {
    let mut s = armed_update_row();
    s.set_facts(no_updates());
    s.hover(Some(Focus::Footer(FooterItem::WindowsStart)));
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert_eq!(
        o.intents,
        vec![Intent::WindowsStart],
        "the user moved the selection: Enter works at once"
    );
}

#[test]
fn a_short_double_click_time_keeps_the_default_delay() {
    let mut s = session_without_files();
    s.set_double_click_ms(200);
    type_text(&mut s, "restart");
    press_at(&mut s, VK_RETURN, T0);
    assert!(press_at(&mut s, VK_RETURN, T0 + 599).intents.is_empty());
    assert!(!press_at(&mut s, VK_RETURN, T0 + 600).intents.is_empty());
}

#[test]
fn a_refusal_with_a_query_arms_nothing() {
    let mut s = session_without_files();
    type_text(&mut s, "restart");
    let (mut s, o) = s.with_refusal(Power::Restart, Refusal::OthersSignedIn, T0);
    assert_eq!(s.view().rows[0].key, "act:restart");
    assert!(!s.view().rows[0].armed && !o.redraw && o.intents.is_empty());
    assert_eq!(o.timer_ms, Timer::Stop);
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert!(
        o.intents.is_empty() && !o.close,
        "the first Enter only arms"
    );
    assert!(s.view().rows[0].armed);
    let o = press_at(&mut s, VK_RETURN, T0 + 1_400);
    assert_eq!(o.intents, vec![power_intent(Power::Restart)]);
    assert_eq!(o.forced_power, None);
    press(&mut s, VK_ESCAPE);
    let first = &s.view().rows[0];
    assert_eq!(first.key, "act:restart-anyway");
    assert!(!first.armed, "an empty query shows it again, unarmed");
}

#[test]
fn a_vanished_armed_row_leaves_nothing_for_an_immediate_enter() {
    let mut s = armed_update_row();
    s.set_facts(no_updates());
    let v = s.view();
    assert_eq!(keys(v), ["app:updater"], "only the app row is left");
    assert!(!v.rows[0].armed);
    assert_eq!(v.focus, Some(Focus::Row(0)), "the top hit is selected");
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert!(
        o.intents.is_empty() && o.forced_power.is_none() && !o.close,
        "the Enter hit nothing: {o:?}"
    );
}

#[test]
fn a_vanished_armed_row_ignores_one_enter_and_any_other_input_ends_that() {
    let mut s = armed_update_row();
    s.set_facts(no_updates());
    assert!(press_at(&mut s, VK_RETURN, T0 + 700).intents.is_empty());
    let o = press_at(&mut s, VK_RETURN, T0 + 800);
    assert!(
        matches!(&o.intents[..], [Intent::Picked { .. }, Intent::Open { .. }]),
        "the next Enter works: {o:?}"
    );
    let mut s = armed_update_row();
    s.set_facts(no_updates());
    press_at(&mut s, VK_DOWN, T0 + 700);
    assert!(
        !press_at(&mut s, VK_RETURN, T0 + 800).intents.is_empty(),
        "a key since the change: Enter works at once"
    );
}

#[test]
fn a_late_change_that_keeps_the_armed_row_keeps_the_enter() {
    let mut s = updates();
    type_text(&mut s, "restart");
    press_at(&mut s, VK_RETURN, T0);
    s.set_recent(vec![doc("C:\\a.txt")]);
    assert!(s.view().rows[0].armed);
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert_eq!(o.intents, vec![power_intent(Power::Restart)]);
}

#[test]
fn a_typed_control_character_changes_nothing() {
    let mut s = session_without_files();
    type_text(&mut s, "restart");
    press_at(&mut s, VK_RETURN, T0);
    for c in ["\r", "\t", "\u{8}", "\u{1b}", ""] {
        let o = s.text(c, &decompose, T0 + 10);
        assert_eq!(o, Outcome::default(), "{c:?}");
    }
    assert!(s.view().rows[0].armed, "still armed");
    assert_eq!(s.view().query, "restart");
    // A real character still ends the arming.
    s.text("x", &decompose, T0 + 20);
    assert_eq!(s.view().query, "restartx");
}

#[test]
fn a_typed_control_character_keeps_a_menu_open() {
    let mut s = session();
    for _ in 0..3 {
        press(&mut s, VK_TAB);
    }
    press(&mut s, VK_RETURN);
    assert!(s.view().menu.is_some());
    s.text("\r", &decompose, T0);
    assert!(s.view().menu.is_some());
}

#[test]
fn a_held_escape_clears_the_query_but_does_not_close() {
    let mut s = session_without_files();
    type_text(&mut s, "note");
    let o = press(&mut s, VK_ESCAPE);
    assert!(!o.close && s.view().query.is_empty());
    let o = repeat_at(&mut s, VK_ESCAPE, T0 + 30);
    assert_eq!(o, Outcome::default(), "the repeat is ignored");
    assert!(press(&mut s, VK_ESCAPE).close, "a fresh Esc closes");
}

#[test]
fn modifiers_a_held_enter_and_a_held_escape_do_not_disarm() {
    let mut s = session_without_files();
    type_text(&mut s, "restart");
    press_at(&mut s, VK_RETURN, T0);
    for (vk, repeat) in [
        (0x10, false),
        (0x11, false),
        (0x12, false),
        (VK_RETURN, true),
    ] {
        s.key(vk, false, false, repeat, T0 + 50);
        assert!(s.view().rows[0].armed, "vk {vk:#x}");
    }
    repeat_at(&mut s, VK_ESCAPE, T0 + 60);
    assert!(s.view().rows[0].armed && s.view().query == "restart");
}

#[test]
fn an_accepted_files_answer_restates_the_timer() {
    let mut s = session();
    type_at(&mut s, "report", 1_000);
    let o = s.timer(1_100);
    let [Intent::FileQuery { generation, .. }] = &o.intents[..] else {
        panic!("{:?}", o.intents)
    };
    assert_eq!(o.timer_ms, Timer::Start(FILES_ANSWER_TIMEOUT_MS as u32));
    let stale = s.set_files(generation + 1_000_000, Vec::new());
    assert_eq!(
        stale.timer_ms,
        Timer::Keep,
        "a stale answer leaves the timer"
    );
    let o = s.set_files(*generation, Vec::new());
    assert_eq!(o.timer_ms, Timer::Stop, "no wake 5 s later");
}

#[test]
fn an_accepted_files_answer_keeps_an_arming_timer() {
    let mut s = session();
    type_at(&mut s, "restart", 1_000);
    let o = s.timer(1_100);
    let [Intent::FileQuery { generation, .. }] = &o.intents[..] else {
        panic!("{:?}", o.intents)
    };
    press_at(&mut s, VK_RETURN, 1_200);
    let o = s.set_files(*generation, Vec::new());
    assert_eq!(o.timer_ms, Timer::Start(ARM_MS as u32));
}
