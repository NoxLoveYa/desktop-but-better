use super::*;
use crate::nav::ARM_MS;
use crate::view::Hint;

const SOMEONE: &str = "Someone else is still signed in to this PC.";

fn row_of<'a>(v: &'a View, key: &str) -> &'a crate::view::Row {
    v.rows.iter().find(|r| r.key == key).expect("row")
}

#[test]
fn restart_arms_then_the_second_enter_acts_and_closes() {
    let mut s = session_with(
        base_entries(),
        Facts {
            file_search: false,
            ..facts()
        },
    );
    type_text(&mut s, "restart");
    assert_eq!(s.view().rows[0].key, "act:restart");
    let o = press_at(&mut s, VK_RETURN, T0);
    assert!(o.intents.is_empty() && !o.close && o.redraw);
    assert_eq!(
        o.timer_ms,
        Some(ARM_MS as u32),
        "the arming timeout is asked for"
    );
    let armed = &s.view().rows[0];
    assert!(armed.armed);
    assert_eq!(armed.detail, "Press Enter again to restart");
    let o = press_at(&mut s, VK_RETURN, T0 + 500);
    assert_eq!(o.intents, vec![power_intent(Power::Restart)]);
    assert_eq!(o.forced_power, None);
    assert!(o.close);
}

#[test]
fn lock_acts_at_once() {
    let mut s = session();
    type_text(&mut s, "lock");
    let o = press(&mut s, VK_RETURN);
    assert_eq!(o.intents, vec![power_intent(Power::Lock)]);
    assert!(o.close);
}

#[test]
fn any_other_key_and_the_clock_disarm() {
    let mut s = session();
    type_text(&mut s, "restart");
    press_at(&mut s, VK_RETURN, T0);
    press_at(&mut s, VK_LEFT, T0 + 10);
    assert!(!s.view().rows[0].armed);
    assert!(
        press_at(&mut s, VK_RETURN, T0 + 20).intents.is_empty(),
        "armed again, not acted"
    );
    let o = s.timer(T0 + 20 + ARM_MS);
    assert!(o.redraw && !s.view().rows[0].armed);
    assert_eq!(o.timer_ms, None);
    assert!(press_at(&mut s, VK_RETURN, T0 + 4_000).intents.is_empty());
}

#[test]
fn a_modifier_alone_does_not_disarm() {
    let mut s = session();
    type_text(&mut s, "restart");
    press_at(&mut s, VK_RETURN, T0);
    s.key(0x10, false, true, T0 + 1);
    assert!(s.view().rows[0].armed);
}

#[test]
fn update_rows_exist_only_while_updates_are_pending() {
    let mut s = session();
    type_text(&mut s, "update");
    assert!(keys(s.view()).iter().all(|k| !k.starts_with("act:update")));
    assert!(!s.view().updates_pending);
    s.set_facts(Facts {
        updates_pending: true,
        ..facts()
    });
    assert!(s.view().updates_pending);
    for key in ["act:update-restart", "act:update-shutdown"] {
        assert!(keys(s.view()).contains(&key), "{key}");
    }
    assert_eq!(s.view().hint, None::<Hint>);
}

#[test]
fn update_and_shut_down_arms_like_the_other_power_rows() {
    let mut s = session_with(
        base_entries(),
        Facts {
            updates_pending: true,
            ..facts()
        },
    );
    type_text(&mut s, "update and shut");
    assert_eq!(s.view().rows[0].key, "act:update-shutdown");
    assert!(press(&mut s, VK_RETURN).intents.is_empty());
    let o = press_at(&mut s, VK_RETURN, T0 + 1);
    assert_eq!(o.intents, vec![power_intent(Power::UpdateShutDown)]);
}

#[test]
fn a_refused_power_action_reopens_with_an_armed_anyway_row() {
    let mut s = session().with_refusal(Power::Restart, Refusal::OthersSignedIn, T0);
    let v = s.view();
    let first = &v.rows[0];
    assert_eq!(
        (first.key.as_str(), first.title.as_str()),
        ("act:restart-anyway", "Restart anyway")
    );
    assert!(first.armed);
    assert!(first.detail.starts_with(SOMEONE), "{}", first.detail);
    assert_eq!(v.focus, Some(Focus::Row(0)));
    let o = press_at(&mut s, VK_RETURN, T0 + 400);
    assert_eq!(o.forced_power, Some(Power::Restart));
    assert!(o.intents.is_empty(), "a plain power intent never goes out");
    assert!(o.close);
}

#[test]
fn the_anyway_row_needs_a_second_enter_after_the_arming_ran_out() {
    let mut s = session().with_refusal(Power::ShutDown, Refusal::OthersSignedIn, T0);
    let o = s.timer(T0 + ARM_MS);
    assert!(o.redraw && !s.view().rows[0].armed);
    assert_eq!(s.view().rows[0].detail, SOMEONE);
    let o = press_at(&mut s, VK_RETURN, T0 + 4_000);
    assert_eq!(o.forced_power, None, "the first Enter only arms");
    assert!(s.view().rows[0].armed);
    let o = press_at(&mut s, VK_RETURN, T0 + 4_100);
    assert_eq!(o.forced_power, Some(Power::ShutDown));
}

#[test]
fn the_anyway_row_covers_the_update_rows_and_ignores_lock() {
    let o = session().with_refusal(Power::UpdateShutDown, Refusal::OthersSignedIn, T0);
    assert_eq!(o.view().rows[0].title, "Update and shut down anyway");
    let o = session().with_refusal(Power::UpdateRestart, Refusal::OthersSignedIn, T0);
    assert_eq!(o.view().rows[0].title, "Update and restart anyway");
    let lock = session().with_refusal(Power::Lock, Refusal::OthersSignedIn, T0);
    assert!(lock.view().rows.is_empty());
}

#[test]
fn another_key_ends_the_anyway_arming_and_a_plain_restart_stays_plain() {
    let mut s = session().with_refusal(Power::Restart, Refusal::OthersSignedIn, T0);
    type_text(&mut s, "restart");
    assert_eq!(
        s.view().rows[0].key,
        "act:restart-anyway",
        "the notice stays on top"
    );
    assert!(!s.view().rows[0].armed, "a typed character ends the arming");
    let plain = row_of(s.view(), "act:restart");
    assert!(!plain.armed);
    s.hover(Some(Focus::Row(1)));
    press_at(&mut s, VK_RETURN, T0 + 100);
    let o = press_at(&mut s, VK_RETURN, T0 + 200);
    assert_eq!(o.intents, vec![power_intent(Power::Restart)]);
    assert_eq!(o.forced_power, None);
}

#[test]
fn the_anyway_row_has_no_context_menu() {
    let mut s = session().with_refusal(Power::Restart, Refusal::OthersSignedIn, T0);
    s.click(Focus::Row(0), true, T0);
    assert!(s.view().menu.is_none());
}
