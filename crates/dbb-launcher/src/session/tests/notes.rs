//! The note line of the command modes, row by row of `docs/launcher-extras.md` §3.6.

use super::kill::{killing, prog};
use super::*;
use crate::catalog::Engine;
use crate::view::Note;

fn note_of(typed: &str) -> Option<Note> {
    let mut s = cmd_session();
    type_text(&mut s, typed);
    s.view().note.clone()
}

#[test]
fn the_empty_state_lists_the_prefixes_while_commands_are_on() {
    assert_eq!(cmd_session().view().note, Some(Note::Prefixes));
    let off = session_with(
        base_entries(),
        Facts {
            commands: false,
            ..cmd_facts()
        },
    );
    assert_eq!(off.view().note, None);
    // Esc back to the empty query brings it back.
    let mut s = cmd_session();
    type_text(&mut s, "x");
    assert_eq!(s.view().note, None);
    press(&mut s, VK_ESCAPE);
    assert_eq!(s.view().note, Some(Note::Prefixes));
}

#[test]
fn a_bare_prefix_explains_its_mode() {
    assert_eq!(note_of(">"), Some(Note::Run));
    assert_eq!(note_of("?"), Some(Note::Web(Engine::DuckDuckGo)));
    assert_eq!(note_of("="), Some(Note::Calc));
    assert_eq!(note_of("=x"), Some(Note::Calc));
    assert_eq!(note_of("kill"), Some(Note::KillWord));
    assert_eq!(note_of("KILL"), Some(Note::KillWord));
    assert_eq!(note_of("kill "), Some(Note::ReadingProcesses));
}

#[test]
fn a_typed_argument_needs_no_note() {
    for typed in [">x", "?x", "=1+1", "killer", "kill x y"] {
        let note = note_of(typed);
        assert!(
            note.is_none() || note == Some(Note::ReadingProcesses),
            "{typed:?}: {note:?}"
        );
    }
    assert_eq!(note_of(">x"), None);
    assert_eq!(note_of("?x"), None);
    assert_eq!(note_of("=1+1"), None);
    assert_eq!(note_of("killer"), None);
}

#[test]
fn the_web_note_names_the_engine() {
    let mut s = session_with(
        base_entries(),
        Facts {
            engine: Engine::Bing,
            ..cmd_facts()
        },
    );
    type_text(&mut s, "?");
    assert_eq!(s.view().note, Some(Note::Web(Engine::Bing)));
}

#[test]
fn the_kill_notes_follow_the_listing() {
    let mut s = killing("", vec![prog("Notepad", 4312, 1, false)]);
    assert_eq!(s.view().note, Some(Note::Kill));
    type_text(&mut s, "no");
    assert_eq!(s.view().note, None);
}

#[test]
fn commands_off_gives_no_command_note_at_all() {
    let mut s = session_with(
        base_entries(),
        Facts {
            commands: false,
            ..cmd_facts()
        },
    );
    for typed in [">", "?", "=", "kill", "kill "] {
        backspaces(&mut s, 5);
        type_text(&mut s, typed);
        assert_eq!(s.view().note, None, "{typed:?}");
    }
}

#[test]
fn an_actions_note_shows_instead_and_the_next_key_restores_the_mode_note() {
    let mut s = cmd_session();
    type_text(&mut s, ">");
    s.replayed_enter(false, false, T0);
    // Nothing is selected on `>`: no note from the replay.
    assert_eq!(s.view().note, Some(Note::Run));
    type_text(&mut s, "x");
    s.replayed_enter(false, false, T0);
    assert_eq!(s.view().note, Some(Note::PressEnterToRun));
    press(&mut s, VK_LEFT);
    assert_eq!(s.view().note, None);
}
