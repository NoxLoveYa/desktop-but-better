use super::*;
use crate::nav::ARM_MS;
use crate::view::Hint;

const SOMEONE: &str = "Someone else is still signed in to this PC.";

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
        Timer::Start(ARM_MS as u32),
        "the arming timeout is asked for"
    );
    let armed = &s.view().rows[0];
    assert!(armed.armed);
    assert_eq!(armed.detail, "Press Enter again to restart");
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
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
    let mut s = session_without_files();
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
    assert_eq!(o.timer_ms, Timer::Stop);
    assert!(press_at(&mut s, VK_RETURN, T0 + 4_000).intents.is_empty());
}

#[test]
fn an_armed_row_keeps_a_timer_until_it_times_out() {
    let mut s = session_without_files();
    type_text(&mut s, "restart");
    press_at(&mut s, VK_RETURN, T0);
    let o = s.timer(T0 + 1_000);
    assert_eq!(o.timer_ms, Timer::Start(2_000));
    assert!(s.view().rows[0].armed && !o.redraw);
    let o = s.timer(T0 + ARM_MS - 1);
    assert_eq!(o.timer_ms, Timer::Start(1));
    assert_eq!(s.timer(T0 + ARM_MS).timer_ms, Timer::Stop);
}

#[test]
fn a_held_enter_never_arms_acts_or_forces() {
    let power_rows = [
        ("restart", Power::Restart),
        ("shut down", Power::ShutDown),
        ("update and restart", Power::UpdateRestart),
        ("update and shut", Power::UpdateShutDown),
    ];
    for (query, power) in power_rows {
        let mut s = session_with(
            base_entries(),
            Facts {
                updates_pending: true,
                ..facts()
            },
        );
        type_text(&mut s, query);
        let o = press_at(&mut s, VK_RETURN, T0);
        assert!(
            o.intents.is_empty() && !o.close,
            "{query}: the first Enter arms"
        );
        for t in [50, 100, 700] {
            let o = repeat_at(&mut s, VK_RETURN, T0 + t);
            assert!(
                o.intents.is_empty() && o.forced_power.is_none() && !o.close,
                "{query}: a held Enter at +{t} ms"
            );
            assert_eq!(o.timer_ms, Timer::Keep);
        }
        assert!(s.view().rows[0].armed, "{query}: still armed");
        let o = press_at(&mut s, VK_RETURN, T0 + 800);
        assert_eq!(
            o.intents,
            vec![power_intent(power)],
            "{query}: a fresh Enter acts"
        );
    }
}

#[test]
fn a_held_enter_does_not_arm_a_fresh_power_row() {
    let mut s = session();
    type_text(&mut s, "restart");
    let o = repeat_at(&mut s, VK_RETURN, T0);
    assert!(o.intents.is_empty() && !o.redraw && !s.view().rows[0].armed);
    assert!(press_at(&mut s, VK_RETURN, T0 + 1).intents.is_empty());
    assert!(s.view().rows[0].armed, "a fresh Enter arms");
}

#[test]
fn a_held_enter_on_the_anyway_row_does_not_force() {
    let (mut s, _) = session().with_refusal(Power::Restart, Refusal::OthersSignedIn, T0);
    let o = repeat_at(&mut s, VK_RETURN, T0 + 700);
    assert!(o.intents.is_empty() && o.forced_power.is_none() && !o.close && !o.redraw);
    assert!(!s.view().rows[0].armed, "a held Enter does not even arm");
    let o = press_at(&mut s, VK_RETURN, T0 + 800);
    assert!(
        o.forced_power.is_none() && s.view().rows[0].armed,
        "a fresh Enter arms"
    );
    let o = repeat_at(&mut s, VK_RETURN, T0 + 1_500);
    assert!(o.forced_power.is_none() && !o.close);
    let o = press_at(&mut s, VK_RETURN, T0 + 1_500);
    assert_eq!(
        o.forced_power,
        Some(Power::Restart),
        "a second fresh Enter forces"
    );
}

#[test]
fn a_double_click_on_a_power_row_only_arms_and_a_late_second_click_acts() {
    let mut s = session();
    type_text(&mut s, "restart");
    let o = s.click(Focus::Row(0), false, T0);
    assert!(o.intents.is_empty() && !o.close && s.view().rows[0].armed);
    let o = s.click(Focus::Row(0), false, T0 + 200);
    assert!(
        o.intents.is_empty() && !o.close,
        "a double-click does not act"
    );
    assert!(s.view().rows[0].armed, "and the arming stays");
    let o = s.click(Focus::Row(0), false, T0 + CLICK_CONFIRM_MS - 1);
    assert!(o.intents.is_empty());
    let o = s.click(Focus::Row(0), false, T0 + 700);
    assert_eq!(o.intents, vec![power_intent(Power::Restart)]);
    assert!(o.close);
}

#[test]
fn a_second_click_after_the_arming_window_arms_again() {
    let mut s = session();
    type_text(&mut s, "restart");
    s.click(Focus::Row(0), false, T0);
    let o = s.click(Focus::Row(0), false, T0 + ARM_MS + 100);
    assert!(o.intents.is_empty() && s.view().rows[0].armed);
}

#[test]
fn an_enter_confirms_a_click_arming_only_after_the_confirm_delay() {
    let mut s = session();
    type_text(&mut s, "restart");
    s.click(Focus::Row(0), false, T0);
    let o = press_at(&mut s, VK_RETURN, T0 + 100);
    assert!(o.intents.is_empty() && !o.close, "inside the delay");
    assert!(s.view().rows[0].armed);
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert_eq!(o.intents, vec![power_intent(Power::Restart)]);
}

#[test]
fn a_modifier_alone_does_not_disarm() {
    let mut s = session();
    type_text(&mut s, "restart");
    press_at(&mut s, VK_RETURN, T0);
    s.key(0x10, false, true, false, T0 + 1);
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
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert_eq!(o.intents, vec![power_intent(Power::UpdateShutDown)]);
}

#[test]
fn a_refused_power_action_reopens_with_an_unarmed_anyway_row() {
    let (mut s, _) = session().with_refusal(Power::Restart, Refusal::OthersSignedIn, T0);
    let v = s.view();
    let first = &v.rows[0];
    assert_eq!(
        (first.key.as_str(), first.title.as_str()),
        ("act:restart-anyway", "Restart anyway")
    );
    assert!(!first.armed, "forcing is never armed by the reopen");
    assert!(first.detail.starts_with(SOMEONE), "{}", first.detail);
    assert_eq!(v.focus, Some(Focus::Row(0)));
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert!(o.forced_power.is_none() && o.intents.is_empty() && !o.close);
    assert!(s.view().rows[0].armed, "the first Enter arms");
    let o = press_at(&mut s, VK_RETURN, T0 + 1_400);
    assert_eq!(o.forced_power, Some(Power::Restart));
    assert!(o.intents.is_empty(), "a plain power intent never goes out");
    assert!(o.close);
}

#[test]
fn with_refusal_arms_nothing_and_asks_for_no_timer() {
    let (s, o) = session().with_refusal(Power::Restart, Refusal::OthersSignedIn, T0);
    assert_eq!(o.timer_ms, Timer::Stop);
    assert!(o.redraw && o.intents.is_empty() && !o.close && o.forced_power.is_none());
    assert!(!s.view().rows[0].armed);
    let (_, o) = session().with_refusal(Power::Lock, Refusal::OthersSignedIn, T0);
    assert_eq!(o, Outcome::default(), "an action that cannot be refused");
}

#[test]
fn a_click_on_the_anyway_row_only_arms() {
    let (mut s, _) = session().with_refusal(Power::Restart, Refusal::OthersSignedIn, T0);
    let o = s.click(Focus::Row(0), false, T0 + 300);
    assert!(o.forced_power.is_none() && o.intents.is_empty() && !o.close);
    assert!(s.view().rows[0].armed, "the click arms");
    let o = s.click(Focus::Row(0), false, T0 + 400);
    assert!(
        o.forced_power.is_none() && !o.close,
        "a double-click never forces"
    );
    let o = s.click(Focus::Row(0), false, T0 + 1_000);
    assert_eq!(
        o.forced_power,
        Some(Power::Restart),
        "a second click forces"
    );
}

#[test]
fn the_anyway_arming_runs_out_like_any_other() {
    let (mut s, _) = session().with_refusal(Power::ShutDown, Refusal::OthersSignedIn, T0);
    assert_eq!(s.view().rows[0].detail, SOMEONE);
    press_at(&mut s, VK_RETURN, T0 + 100);
    assert!(s.view().rows[0].armed);
    let o = s.timer(T0 + 100 + ARM_MS);
    assert!(o.redraw && !s.view().rows[0].armed);
    assert_eq!(s.view().rows[0].detail, SOMEONE);
    let o = press_at(&mut s, VK_RETURN, T0 + 4_000);
    assert_eq!(o.forced_power, None, "the first Enter only arms");
    assert!(s.view().rows[0].armed);
    let o = press_at(&mut s, VK_RETURN, T0 + 4_700);
    assert_eq!(o.forced_power, Some(Power::ShutDown));
}

#[test]
fn the_anyway_row_covers_the_update_rows_and_ignores_lock() {
    let (o, _) = session().with_refusal(Power::UpdateShutDown, Refusal::OthersSignedIn, T0);
    assert_eq!(o.view().rows[0].title, "Update and shut down anyway");
    let (o, _) = session().with_refusal(Power::UpdateRestart, Refusal::OthersSignedIn, T0);
    assert_eq!(o.view().rows[0].title, "Update and restart anyway");
    let (lock, _) = session().with_refusal(Power::Lock, Refusal::OthersSignedIn, T0);
    assert!(lock.view().rows.is_empty());
}

#[test]
fn a_query_hides_the_anyway_row_and_a_plain_restart_stays_plain() {
    let (mut s, _) = session().with_refusal(Power::Restart, Refusal::OthersSignedIn, T0);
    type_text(&mut s, "restart");
    assert!(
        keys(s.view()).iter().all(|k| !k.ends_with("-anyway")),
        "{:?}",
        keys(s.view())
    );
    assert_eq!(s.view().rows[0].key, "act:restart");
    assert!(
        !s.view().rows[0].armed,
        "a typed character ended the arming"
    );
    press_at(&mut s, VK_RETURN, T0 + 100);
    let o = press_at(&mut s, VK_RETURN, T0 + 800);
    assert_eq!(o.intents, vec![power_intent(Power::Restart)]);
    assert_eq!(o.forced_power, None);
}

#[test]
fn the_anyway_row_is_never_the_default_selection_of_a_query() {
    let (mut s, _) = session_with(
        base_entries(),
        Facts {
            file_search: false,
            ..facts()
        },
    )
    .with_refusal(Power::Restart, Refusal::OthersSignedIn, T0);
    type_text(&mut s, "zzzz");
    assert!(s.view().rows.is_empty(), "{:?}", keys(s.view()));
    for t in [100, 200] {
        let o = press_at(&mut s, VK_RETURN, T0 + t);
        assert!(o.intents.is_empty() && o.forced_power.is_none() && !o.close);
    }
    press(&mut s, VK_ESCAPE);
    let first = &s.view().rows[0];
    assert_eq!(
        first.key, "act:restart-anyway",
        "an empty query shows it again"
    );
    assert!(!first.armed, "unarmed: its second Enter needs a first");
}

#[test]
fn the_anyway_key_acts_only_for_this_sessions_refusal() {
    let mut s = session();
    let mut entries = base_entries();
    let mut rogue = app("act:shutdown-anyway", "Rogue", None);
    rogue.kind = Kind::Action;
    entries.push(rogue);
    s.set_catalog(catalog_of(entries));
    type_text(&mut s, "rogue");
    let o = press_at(&mut s, VK_RETURN, T0);
    let o2 = press_at(&mut s, VK_RETURN, T0 + 700);
    assert!(o.forced_power.is_none() && o2.forced_power.is_none() && !o2.close);
}

#[test]
fn the_anyway_row_has_no_context_menu() {
    let (mut s, _) = session().with_refusal(Power::Restart, Refusal::OthersSignedIn, T0);
    s.click(Focus::Row(0), true, T0);
    assert!(s.view().menu.is_none());
}
