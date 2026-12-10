//! The `kill ` mode (`docs/launcher-extras.md` §3.3): the listing request, rows, the two-Enter end with the confirm delay,
//! elevated programs, vanishing rows, the menu and the failure note.

use super::*;
use crate::catalog::ProcItem;
use crate::intent::{Need, ProcRef};
use crate::view::{Note, Section};

const MB: u64 = 1024 * 1024;

fn proc_ref(pid: u32) -> ProcRef {
    ProcRef {
        pid,
        created: u64::from(pid) * 10,
    }
}

pub(super) fn prog(name: &str, pid: u32, windows: usize, elevated: bool) -> ProcItem {
    let image = format!("{}.exe", name.to_lowercase().replace(' ', ""));
    ProcItem {
        key: format!("proc:c:\\apps\\{image}"),
        name: name.to_owned(),
        path: Some(format!("C:\\apps\\{image}")),
        image,
        procs: vec![proc_ref(pid)],
        memory: Some(u64::from(pid) % 100 * MB),
        windows,
        admin: if elevated {
            vec![proc_ref(pid)]
        } else {
            Vec::new()
        },
    }
}

/// A program of two processes: `pid` normal and `admin_pid` elevated.
fn mixed(name: &str, pid: u32, admin_pid: u32) -> ProcItem {
    let mut p = prog(name, pid, 2, false);
    p.procs.push(proc_ref(admin_pid));
    p.admin = vec![proc_ref(admin_pid)];
    p
}

fn entries() -> Vec<crate::catalog::Entry> {
    let mut e = base_entries();
    e.push(app("app:killit", "Kill It With Fire", None));
    e
}

/// A session in the kill mode: `kill ` typed, the listing delivered, then `arg` typed.
pub(super) fn killing(arg: &str, procs: Vec<ProcItem>) -> Session {
    let mut s = session_with(entries(), cmd_facts());
    type_text(&mut s, "kill ");
    s.set_procs(procs);
    type_text(&mut s, arg);
    s
}

fn end(pid: u32, force: bool) -> Intent {
    Intent::EndProcesses {
        procs: vec![proc_ref(pid)],
        force,
    }
}

#[test]
fn entering_the_mode_asks_for_the_programs_once() {
    let mut s = session_with(entries(), cmd_facts());
    assert!(
        type_intents(&mut s, "kill").is_empty(),
        "the word alone is a search"
    );
    assert_eq!(s.view().note, Some(Note::KillWord));
    assert_eq!(
        type_intents(&mut s, " "),
        vec![Intent::Need(Need::Processes)]
    );
    assert_eq!(s.view().note, Some(Note::ReadingProcesses));
    assert!(type_intents(&mut s, "no").is_empty());
    // Enter does nothing while the list is on its way.
    let o = press(&mut s, VK_RETURN);
    assert!(o.intents.is_empty() && !o.close);
    // Leaving and entering again asks again, and the old list is gone.
    s.set_procs(vec![prog("Notepad", 4312, 1, false)]);
    assert_eq!(s.view().rows[0].title, "Notepad");
    backspaces(&mut s, 7);
    assert_eq!(
        type_intents(&mut s, "kill "),
        vec![Intent::Need(Need::Processes)]
    );
    assert!(s.view().rows.is_empty());
    assert_eq!(s.view().note, Some(Note::ReadingProcesses));
}

#[test]
fn kill_alone_lists_the_biggest_programs_and_selects_nothing() {
    let list: Vec<ProcItem> = (1..=10)
        .map(|i| prog(&format!("App {i}"), i, 0, false))
        .collect();
    let mut s = killing("", list);
    let v = s.view();
    assert_eq!(v.rows.len(), 8);
    assert_eq!(v.rows[0].title, "App 10", "most memory first");
    assert!(v.rows.iter().all(|r| r.section == Section::Processes));
    assert_eq!(v.focus, Some(Focus::Field));
    assert_eq!(v.note, Some(Note::Kill));
    let o = press(&mut s, VK_RETURN);
    assert!(o.intents.is_empty() && !o.close, "Enter does nothing");
    assert!(!s.view().rows.iter().any(|r| r.armed));
}

#[test]
fn one_character_selects_nothing_two_select_the_first_row() {
    let list = vec![
        prog("Notepad", 4312, 1, false),
        prog("Nvidia", 77, 0, false),
    ];
    let mut s = killing("n", list);
    assert_eq!(s.view().focus, Some(Focus::Field));
    assert!(press(&mut s, VK_RETURN).intents.is_empty());
    type_text(&mut s, "o");
    assert_eq!(s.view().focus, Some(Focus::Row(0)));
}

#[test]
fn the_first_enter_asks_to_close_the_second_after_the_delay_ends() {
    let mut s = killing("note", vec![prog("Notepad", 4312, 1, false)]);
    assert_eq!(s.view().focus, Some(Focus::Row(0)));
    let o = press_at(&mut s, VK_RETURN, T0);
    assert_eq!(o.intents, vec![end(4312, false)]);
    assert!(!o.close);
    let row = &s.view().rows[0];
    assert!(row.armed);
    assert_eq!(
        row.detail,
        "Asked to close. Press Enter again to end it now."
    );
    // Inside the confirm delay: nothing, and the arming stays.
    let o = press_at(&mut s, VK_RETURN, T0 + 100);
    assert!(o.intents.is_empty() && !o.close);
    assert!(s.view().rows[0].armed);
    // After it: the forced end; the panel stays open for the next one.
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert_eq!(o.intents, vec![end(4312, true)]);
    assert!(!o.close);
    assert!(!s.view().rows[0].armed);
    // A held Enter right after is nothing.
    assert!(repeat_at(&mut s, VK_RETURN, T0 + 750).intents.is_empty());
}

#[test]
fn a_held_enter_never_asks_or_ends() {
    let mut s = killing("note", vec![prog("Notepad", 4312, 1, false)]);
    for t in [0, 50, 100] {
        let o = repeat_at(&mut s, VK_RETURN, T0 + t);
        assert!(o.intents.is_empty() && !o.close, "a held Enter at +{t} ms");
    }
    assert!(!s.view().rows[0].armed, "a held Enter does not even arm");
    assert_eq!(
        press_at(&mut s, VK_RETURN, T0 + 200).intents,
        vec![end(4312, false)]
    );
    for t in [300, 700, 900] {
        let o = repeat_at(&mut s, VK_RETURN, T0 + t);
        assert!(o.intents.is_empty(), "a held Enter at +{t} ms");
    }
    assert!(s.view().rows[0].armed);
    assert_eq!(
        press_at(&mut s, VK_RETURN, T0 + 1_000).intents,
        vec![end(4312, true)]
    );
}

#[test]
fn the_arming_ends_after_three_seconds_and_the_next_enter_asks_again() {
    let mut s = killing("note", vec![prog("Notepad", 4312, 1, false)]);
    press_at(&mut s, VK_RETURN, T0);
    let o = press_at(&mut s, VK_RETURN, T0 + 3_500);
    assert_eq!(o.intents, vec![end(4312, false)], "asks again, never ends");
    assert!(s.view().rows[0].armed);
}

#[test]
fn a_program_without_windows_arms_without_an_intent() {
    let mut s = killing("tray", vec![prog("Tray Tool", 900, 0, false)]);
    let o = press_at(&mut s, VK_RETURN, T0);
    assert!(o.intents.is_empty() && !o.close && o.redraw);
    assert_eq!(
        s.view().rows[0].detail,
        "Press Enter again to end it. Unsaved work is lost."
    );
    assert!(press_at(&mut s, VK_RETURN, T0 + 100).intents.is_empty());
    assert_eq!(
        press_at(&mut s, VK_RETURN, T0 + 700).intents,
        vec![end(900, true)]
    );
}

#[test]
fn a_click_follows_the_same_two_step_delay() {
    let mut s = killing("note", vec![prog("Notepad", 4312, 1, false)]);
    assert_eq!(
        s.click(Focus::Row(0), false, T0).intents,
        vec![end(4312, false)]
    );
    assert!(s.click(Focus::Row(0), false, T0 + 100).intents.is_empty());
    assert_eq!(
        s.click(Focus::Row(0), false, T0 + 700).intents,
        vec![end(4312, true)]
    );
}

#[test]
fn an_elevated_program_only_gets_a_note_and_the_admin_prompt_ends_it() {
    let list = vec![
        prog("Admin Tool", 600, 1, true),
        prog("Admin Plain", 601, 1, false),
    ];
    let mut s = killing("admin t", list);
    assert!(s.view().rows[0].detail.ends_with("Administrator"));
    let o = press_at(&mut s, VK_RETURN, T0);
    assert!(o.intents.is_empty() && !o.close);
    assert_eq!(s.view().note, Some(Note::NeedsAdmin));
    assert!(!s.view().rows[0].armed, "an elevated program never arms");
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert!(o.intents.is_empty(), "never a forced end either");
    // Ctrl+Enter alone does nothing; with Shift the Windows prompt ends it.
    assert!(s.key(VK_RETURN, true, false, false, T0).intents.is_empty());
    let o = s.key(VK_RETURN, true, true, false, T0);
    assert_eq!(
        o.intents,
        vec![Intent::EndElevated {
            procs: vec![ProcRef {
                pid: 600,
                created: 6_000
            }]
        }]
    );
    assert!(o.close, "the prompt is a launch");
}

#[test]
fn a_program_with_normal_and_elevated_processes_ends_the_normal_ones_and_says_so() {
    let end_normal = |force| Intent::EndProcesses {
        procs: vec![proc_ref(700)],
        force,
    };
    let mut s = killing("mixed", vec![mixed("Mixed Tool", 700, 701)]);
    assert!(s.view().rows[0].detail.ends_with("Administrator"));
    // The first Enter arms and asks only the normal process's windows to close: no refusal note.
    let o = press_at(&mut s, VK_RETURN, T0);
    assert_eq!(o.intents, vec![end_normal(false)]);
    assert!(s.view().rows[0].armed);
    assert_eq!(s.view().note, None);
    // The second ends the normal one and the note says what is left.
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert_eq!(o.intents, vec![end_normal(true)]);
    assert_eq!(s.view().note, Some(Note::EndedMixed));
    // Ctrl+Shift+Enter: the Windows prompt names only the elevated process.
    let o = s.key(VK_RETURN, true, true, false, T0);
    assert_eq!(
        o.intents,
        vec![Intent::EndElevated {
            procs: vec![proc_ref(701)]
        }]
    );
    assert!(o.close);
    // The menu has both ways, each with its own processes.
    let mut s = killing("mixed", vec![mixed("Mixed Tool", 700, 701)]);
    press(&mut s, VK_APPS);
    let items = &s.view().menu.as_ref().unwrap().items;
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "End",
            "End now",
            "End the administrator processes (asks for administrator)",
            "Open file location"
        ]
    );
    assert_eq!(items[1].intent, end_normal(true));
    assert_eq!(
        items[2].intent,
        Intent::EndElevated {
            procs: vec![proc_ref(701)]
        }
    );
}

#[test]
fn ctrl_shift_enter_on_a_normal_program_does_nothing() {
    let mut s = killing("note", vec![prog("Notepad", 4312, 1, false)]);
    let o = s.key(VK_RETURN, true, true, false, T0);
    assert!(o.intents.is_empty() && !o.close);
}

#[test]
fn an_armed_row_that_vanishes_makes_the_next_enter_a_no_op() {
    let list = vec![
        prog("Note One", 100, 1, false),
        prog("Note Two", 200, 1, false),
    ];
    let mut s = killing("note", list.clone());
    let first = s.view().rows[0].key.clone();
    press_at(&mut s, VK_RETURN, T0);
    assert!(s.view().rows[0].armed);
    let rest: Vec<ProcItem> = list.into_iter().filter(|p| p.key != first).collect();
    s.set_procs(rest);
    assert!(!s.view().rows.iter().any(|r| r.armed));
    let o = press_at(&mut s, VK_RETURN, T0 + 700);
    assert!(
        o.intents.is_empty(),
        "ignored: it must not act on what took its place"
    );
    let o = press_at(&mut s, VK_RETURN, T0 + 800);
    assert!(
        matches!(&o.intents[..], [Intent::EndProcesses { force: false, .. }]),
        "the next one is a fresh first Enter"
    );
}

#[test]
fn a_selected_program_that_leaves_the_list_swallows_one_enter() {
    let list = vec![
        prog("Note One", 100, 1, false),
        prog("Note Two", 200, 1, false),
    ];
    let mut s = killing("note", list.clone());
    s.hover(Some(Focus::Row(1)));
    s.set_procs(vec![list[0].clone()]);
    assert_eq!(s.view().rows.len(), 1);
    assert!(press_at(&mut s, VK_RETURN, T0).intents.is_empty());
    assert!(!s.view().rows[0].armed);
}

#[test]
fn a_late_listing_keeps_the_selection_and_the_arming_on_their_program() {
    let one = prog("Note One", 100, 1, false);
    let two = prog("Note Two", 200, 1, false);
    let mut s = killing("note", vec![one.clone(), two.clone()]);
    s.hover(Some(Focus::Row(1)));
    press_at(&mut s, VK_RETURN, T0);
    let armed_key = s.view().rows[1].key.clone();
    s.set_procs(vec![prog("Note Zero", 300, 1, false), one, two]);
    let at = s
        .view()
        .rows
        .iter()
        .position(|r| r.key == armed_key)
        .unwrap();
    assert!(s.view().rows[at].armed);
    assert_eq!(s.view().focus, Some(Focus::Row(at)));
}

#[test]
fn kill_it_still_offers_the_app_one_move_away() {
    let mut s = killing("it", vec![]);
    let v = s.view();
    assert_eq!(v.rows.len(), 1);
    assert_eq!(
        (v.rows[0].section, v.rows[0].key.as_str()),
        (Section::Apps, "app:killit")
    );
    assert_eq!(v.focus, Some(Focus::Field), "never the default selection");
    assert!(press(&mut s, VK_RETURN).intents.is_empty());
    press(&mut s, VK_DOWN);
    let o = press(&mut s, VK_RETURN);
    assert!(o.close);
    assert!(matches!(o.intents.last(), Some(Intent::Open { key, .. }) if key == "app:killit"));
    // With a matching program, the program is first and selected; the app follows.
    let s = killing("it", vec![prog("It Tool", 42, 0, false)]);
    assert_eq!(s.view().rows.len(), 2);
    assert_eq!(s.view().rows[0].kind, Kind::Process);
    assert_eq!(s.view().rows[1].key, "app:killit");
    assert_eq!(s.view().focus, Some(Focus::Row(0)));
}

#[test]
fn a_pid_gives_that_process_as_its_own_row() {
    let s = killing("4312", vec![prog("Notepad", 4312, 1, false)]);
    let v = s.view();
    assert_eq!(v.rows[0].key, "pid:4312");
    assert!(v.rows[0].detail.contains("PID 4312"));
    assert_eq!(v.focus, Some(Focus::Row(0)));
}

#[test]
fn the_program_menu_ends_gracefully_ends_now_or_opens_the_folder() {
    let mut s = killing("note", vec![prog("Notepad", 4312, 1, false)]);
    press(&mut s, VK_APPS);
    let labels = |s: &Session| -> Vec<String> {
        s.view()
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .map(|i| i.label.clone())
            .collect()
    };
    assert_eq!(labels(&s), ["End", "End now", "Open file location"]);
    press(&mut s, VK_DOWN);
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![end(4312, true)],
        "the menu is the confirmation"
    );
    assert!(!o.close);
    press(&mut s, VK_APPS);
    press(&mut s, VK_END);
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::Locate {
            path: "C:\\apps\\notepad.exe".to_owned()
        }]
    );
    assert!(o.close);
    // An elevated program has the Windows prompt only.
    let mut s = killing("admin", vec![prog("Admin Tool", 600, 1, true)]);
    press(&mut s, VK_APPS);
    assert_eq!(
        labels(&s),
        ["End (asks for administrator)", "Open file location"]
    );
}

#[test]
fn a_refused_end_shows_the_note_and_disarms_the_row() {
    let mut s = killing("note", vec![prog("Notepad", 4312, 1, false)]);
    press_at(&mut s, VK_RETURN, T0);
    let key = s.view().rows[0].key.clone();
    let text = "Windows refused to end Notepad.".to_owned();
    s.end_failed(&key, text.clone());
    assert_eq!(s.view().note, Some(Note::EndFailed(text)));
    assert!(!s.view().rows[0].armed);
    press(&mut s, VK_END);
    assert_eq!(s.view().note, None);
}
