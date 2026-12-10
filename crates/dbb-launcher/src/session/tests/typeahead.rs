//! An Enter the type-ahead replayed never runs a command, ends a program or opens the web
//! (`docs/launcher-extras.md` §3.7 rule 4); on any other row it is an ordinary Enter.

use super::kill::{killing, prog};
use super::windows::win;
use super::*;
use crate::view::Note;

/// A replayed Enter did nothing but show the note.
#[track_caller]
fn assert_only_the_note(o: &Outcome, s: &Session) {
    assert!(o.intents.is_empty(), "{:?}", o.intents);
    assert!(!o.close && o.forced_power.is_none());
    assert!(o.redraw);
    assert_eq!(s.view().note, Some(Note::PressEnterToRun));
}

#[test]
fn a_replayed_enter_on_a_run_row_runs_nothing_and_a_real_one_does() {
    let mut s = cmd_session();
    type_text(&mut s, ">notepad");
    let o = s.replayed_enter(false, false, T0);
    assert_only_the_note(&o, &s);
    let o = press_at(&mut s, VK_RETURN, T0 + 1);
    assert_eq!(
        o.intents,
        vec![Intent::Run {
            line: "notepad".to_owned(),
            admin: false
        }]
    );
    assert!(o.close);
    assert_eq!(s.view().note, None);
}

#[test]
fn a_replayed_ctrl_shift_enter_runs_nothing_either() {
    let mut s = cmd_session();
    type_text(&mut s, ">notepad");
    let o = s.replayed_enter(true, true, T0);
    assert_only_the_note(&o, &s);
}

#[test]
fn a_replayed_enter_on_a_program_neither_asks_nor_arms() {
    let mut s = killing("note", vec![prog("Notepad", 4312, 1, false)]);
    let o = s.replayed_enter(false, false, T0);
    assert_only_the_note(&o, &s);
    assert!(!s.view().rows[0].armed);
    // The real Enter is the first of the two.
    let o = press_at(&mut s, VK_RETURN, T0 + 5);
    assert!(matches!(
        &o.intents[..],
        [Intent::EndProcesses { force: false, .. }]
    ));
    assert!(s.view().rows[0].armed);
    // A replay cannot be the second one.
    let o = s.replayed_enter(false, false, T0 + 900);
    assert!(o.intents.is_empty() && !o.close);
    assert!(s.view().rows[0].armed, "still armed, nothing ended");
}

#[test]
fn a_replayed_enter_on_the_web_row_opens_nothing() {
    let mut s = cmd_session();
    type_text(&mut s, "?rust");
    let o = s.replayed_enter(false, false, T0);
    assert_only_the_note(&o, &s);
    let o = press_at(&mut s, VK_RETURN, T0 + 1);
    assert!(matches!(&o.intents[..], [Intent::OpenUrl { .. }]));
}

#[test]
fn a_replayed_enter_through_an_open_menu_of_a_command_does_nothing() {
    let mut s = cmd_session();
    type_text(&mut s, ">notepad");
    press(&mut s, VK_APPS);
    assert!(s.view().menu.is_some());
    let o = s.replayed_enter(false, false, T0);
    assert!(o.intents.is_empty() && !o.close);
    assert_eq!(s.view().note, Some(Note::PressEnterToRun));
    assert!(s.view().menu.is_some(), "the menu stays");
}

#[test]
fn a_replayed_enter_on_an_app_opens_it_like_a_real_one() {
    let mut a = cmd_session();
    let mut b = cmd_session();
    type_text(&mut a, "notepad");
    type_text(&mut b, "notepad");
    let replayed = a.replayed_enter(false, false, T0);
    let real = b.key(VK_RETURN, false, false, false, T0);
    assert_eq!(replayed.intents, real.intents);
    assert!(replayed.close && matches!(replayed.intents.last(), Some(Intent::Open { .. })));
    assert_eq!(a.view().note, None);
}

#[test]
fn a_replayed_enter_on_a_window_switches_to_it() {
    let mut s = cmd_session();
    s.set_windows(vec![win(11, "#general - Discord", "Discord", None)]);
    type_text(&mut s, "general");
    let o = s.replayed_enter(false, false, T0);
    assert_eq!(o.intents, vec![Intent::Switch { hwnd: 11 }]);
    assert!(o.close);
}

#[test]
fn a_replayed_enter_on_a_bare_prefix_has_nothing_to_act_on() {
    let mut s = cmd_session();
    type_text(&mut s, ">");
    let o = s.replayed_enter(false, false, T0);
    assert!(o.intents.is_empty() && !o.close);
}

#[test]
fn a_replayed_enter_on_a_power_row_arms_like_a_real_one() {
    let mut s = cmd_session();
    type_text(&mut s, "restart");
    let o = s.replayed_enter(false, false, T0);
    assert!(o.intents.is_empty() && !o.close);
    assert!(s.view().rows[0].armed, "the first Enter arms, as ever");
}

#[test]
fn the_note_goes_with_the_next_key_or_text() {
    let mut s = cmd_session();
    type_text(&mut s, ">notepad");
    s.replayed_enter(false, false, T0);
    s.text("x", &decompose, T0);
    assert_eq!(s.view().note, None);
    s.replayed_enter(false, false, T0);
    press(&mut s, VK_DOWN);
    assert_eq!(s.view().note, None);
}
