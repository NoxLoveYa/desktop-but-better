//! The `>` run mode (`docs/launcher-extras.md` §3.2): rows, Enter, Ctrl+Shift+Enter, completions, Tab, the menu, the data
//! request and the setting.

use super::*;
use crate::intent::Need;
use crate::run::RunWords;
use crate::usage::Usage;
use crate::view::{Note, Section};

fn history() -> Usage {
    let mut u = Usage::default();
    u.record_run("calc");
    u.record_run("notepad C:\\x.txt");
    u.record_run("cmd /k ver");
    u
}

fn run_session() -> Session {
    let mut s = cmd_session();
    s.set_usage(&history());
    s
}

fn words(names: &[&str]) -> Arc<RunWords> {
    Arc::new(RunWords::new(names.iter().map(|n| (*n).to_owned())))
}

fn titles(s: &Session) -> Vec<String> {
    s.view().rows.iter().map(|r| r.title.clone()).collect()
}

#[test]
fn enter_runs_the_typed_line_and_closes() {
    let mut s = run_session();
    type_text(&mut s, ">notepad");
    let v = s.view();
    assert_eq!(v.rows[0].key, "run:");
    assert_eq!(v.rows[0].title, "Run notepad");
    assert_eq!(v.rows[0].section, Section::Run);
    assert_eq!(v.focus, Some(Focus::Row(0)));
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::Run {
            line: "notepad".to_owned(),
            admin: false
        }]
    );
    assert!(o.close);
}

#[test]
fn ctrl_shift_enter_runs_as_administrator_and_ctrl_enter_does_nothing() {
    let mut s = run_session();
    type_text(&mut s, ">notepad");
    let o = s.key(VK_RETURN, true, true, false, T0);
    assert_eq!(
        o.intents,
        vec![Intent::Run {
            line: "notepad".to_owned(),
            admin: true
        }]
    );
    assert!(o.close);
    let o = s.key(VK_RETURN, true, false, false, T0);
    assert!(o.intents.is_empty() && !o.close);
}

#[test]
fn a_bare_prefix_selects_nothing_and_enter_emits_nothing() {
    let mut s = run_session();
    type_text(&mut s, ">");
    let v = s.view();
    assert_eq!(v.focus, Some(Focus::Field), "nothing is selected");
    assert_eq!(v.note, Some(Note::Run));
    assert_eq!(
        titles(&s),
        ["cmd /k ver", "notepad C:\\x.txt", "calc"],
        "the newest first"
    );
    let o = press(&mut s, VK_RETURN);
    assert!(o.intents.is_empty() && !o.close);
    // Spaces after the prefix are still nothing.
    type_text(&mut s, "  ");
    assert!(press(&mut s, VK_RETURN).intents.is_empty());
    // A move makes the choice explicit.
    press(&mut s, VK_DOWN);
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::Run {
            line: "cmd /k ver".to_owned(),
            admin: false
        }]
    );
}

#[test]
fn completions_come_from_the_history_then_the_program_names() {
    let mut s = run_session();
    s.set_run_words(words(&["notepad", "nslookup", "calc"]));
    type_text(&mut s, ">n");
    assert_eq!(
        titles(&s),
        ["Run n", "notepad C:\\x.txt", "notepad", "nslookup"]
    );
    let keys: Vec<&str> = s.view().rows.iter().map(|r| r.key.as_str()).collect();
    assert_eq!(keys, ["run:", "run:h:1", "run:p:notepad", "run:p:nslookup"]);
    // A completion runs its own text.
    s.hover(Some(Focus::Row(1)));
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::Run {
            line: "notepad C:\\x.txt".to_owned(),
            admin: false
        }]
    );
}

#[test]
fn tab_on_a_completion_fills_the_field() {
    let mut s = run_session();
    s.set_run_words(words(&["notepad"]));
    type_text(&mut s, ">note");
    let tab = |s: &mut Session| s.key(VK_TAB, false, false, false, T0);
    // The run row, the history line, then the program name.
    s.hover(Some(Focus::Row(2)));
    assert_eq!(s.view().rows[2].key, "run:p:notepad");
    let o = tab(&mut s);
    assert!(o.intents.is_empty() && !o.close);
    assert_eq!(s.view().query, ">notepad ", "a program name gets a space");
    assert_eq!(s.view().focus, Some(Focus::Row(0)), "back on the run row");
    // A history line is put whole.
    backspaces(&mut s, 9);
    type_text(&mut s, ">cmd");
    s.hover(Some(Focus::Row(1)));
    tab(&mut s);
    assert_eq!(s.view().query, ">cmd /k ver");
    assert_eq!(s.view().rows[0].title, "Run cmd /k ver");
    // Nothing ran.
    assert!(!tab(&mut s).close);
}

#[test]
fn the_run_words_are_asked_for_once_per_entry() {
    let mut s = cmd_session();
    let first = type_intents(&mut s, ">");
    assert_eq!(first, vec![Intent::Need(Need::RunWords)]);
    assert!(
        type_intents(&mut s, "no").is_empty(),
        "typing inside the mode asks nothing"
    );
    backspaces(&mut s, 3);
    assert_eq!(
        type_intents(&mut s, ">"),
        vec![Intent::Need(Need::RunWords)],
        "no words yet: a new entry asks again"
    );
    // The shell hands its cached names at every open; only its cache knows their age, so the entry asks anyway.
    s.set_run_words(words(&["notepad"]));
    backspaces(&mut s, 1);
    assert_eq!(
        type_intents(&mut s, ">"),
        vec![Intent::Need(Need::RunWords)],
        "the words are here: still asked, the shell's cache decides whether to read"
    );
    assert!(
        type_intents(&mut s, "x").is_empty(),
        "typing inside asks nothing"
    );
}

#[test]
fn a_program_name_with_a_space_runs_and_tabs_quoted() {
    let mut s = run_session();
    s.set_run_words(words(&["my tool", "notepad"]));
    type_text(&mut s, ">my");
    let v = s.view();
    assert_eq!(v.rows[1].key, "run:p:my tool");
    assert_eq!(v.rows[1].title, "my tool", "shown as it is");
    s.hover(Some(Focus::Row(1)));
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::Run {
            line: "\"my tool\"".to_owned(),
            admin: false
        }],
        "Enter: not `my` with the argument `tool`"
    );
    // The menu's run says the same.
    s.hover(Some(Focus::Row(1)));
    press(&mut s, VK_APPS);
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::Run {
            line: "\"my tool\"".to_owned(),
            admin: false
        }]
    );
    // Tab: the field holds the quoted name and a space for the arguments.
    s.hover(Some(Focus::Row(1)));
    let o = s.key(VK_TAB, false, false, false, T0);
    assert!(o.intents.iter().all(|i| matches!(i, Intent::Need(_))));
    assert_eq!(s.view().query, ">\"my tool\" ");
    assert_eq!(s.view().rows[0].title, "Run \"my tool\"");
    // A plain name stays plain.
    let mut s = cmd_session();
    s.set_run_words(words(&["my tool", "notepad"]));
    type_text(&mut s, ">note");
    s.hover(Some(Focus::Row(1)));
    s.key(VK_TAB, false, false, false, T0);
    assert_eq!(s.view().query, ">notepad ");
}

#[test]
fn the_history_menu_runs_runs_as_admin_and_forgets() {
    let mut s = run_session();
    type_text(&mut s, ">");
    press(&mut s, VK_DOWN);
    press(&mut s, VK_DOWN);
    assert_eq!(s.view().rows[1].title, "notepad C:\\x.txt");
    press(&mut s, VK_APPS);
    let labels: Vec<String> = s
        .view()
        .menu
        .as_ref()
        .unwrap()
        .items
        .iter()
        .map(|i| i.label.clone())
        .collect();
    assert_eq!(
        labels,
        ["Run", "Run as administrator", "Remove from history"]
    );
    press(&mut s, VK_DOWN);
    press(&mut s, VK_DOWN);
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::ForgetRun {
            line: "notepad C:\\x.txt".to_owned()
        }]
    );
    assert!(!o.close, "the list shows it gone");
    assert_eq!(titles(&s), ["cmd /k ver", "calc"]);
}

#[test]
fn run_menu_picks_run_and_close() {
    let mut s = run_session();
    type_text(&mut s, ">calc");
    press(&mut s, VK_APPS);
    press(&mut s, VK_DOWN);
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::Run {
            line: "calc".to_owned(),
            admin: true
        }]
    );
    assert!(o.close);
}

#[test]
fn a_failed_run_reopens_on_the_line_with_the_reason() {
    let s = run_session();
    let (mut s, o) = s.with_run_failure(
        "nosuchthing",
        "Windows cannot find 'nosuchthing'.".to_owned(),
        T0,
    );
    assert_eq!(needs(&o), vec![Intent::Need(Need::RunWords)]);
    let v = s.view();
    assert_eq!(v.query, ">nosuchthing");
    assert_eq!(v.rows[0].title, "Run nosuchthing");
    assert_eq!(v.focus, Some(Focus::Row(0)));
    assert_eq!(
        v.note,
        Some(Note::RunFailed(
            "Windows cannot find 'nosuchthing'.".to_owned()
        ))
    );
    // Nothing runs on its own, and the next key clears the note.
    assert!(o.intents.iter().all(|i| matches!(i, Intent::Need(_))));
    press(&mut s, VK_END);
    assert_eq!(s.view().note, None);
}

#[test]
fn with_commands_off_a_prefix_is_a_plain_search() {
    let mut s = session_with(
        base_entries(),
        Facts {
            commands: false,
            ..cmd_facts()
        },
    );
    let all = type_intents(&mut s, ">x");
    assert!(all.is_empty(), "no request");
    let v = s.view();
    assert!(v.rows.iter().all(|r| r.kind != Kind::Command));
    assert_eq!(v.note, None);
    // Turning commands on while the text stays makes it a run line.
    let o = s.set_facts(cmd_facts());
    assert_eq!(needs(&o), vec![Intent::Need(Need::RunWords)]);
    assert_eq!(s.view().rows[0].key, "run:");
}
