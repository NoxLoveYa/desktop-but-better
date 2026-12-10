//! The panel's part of the windows and the command modes: the type-ahead's Enter (§3.7 rule 4) and the data the
//! launcher hands over (windows, programs, run words, failures).

use std::sync::Arc;

use dbb_launcher::catalog::{Facts, ProcItem, WinItem};
use dbb_launcher::intent::{Intent, Need, ProcRef, Target};
use dbb_launcher::run::RunWords;
use dbb_launcher::view::{Note, Section};

use super::*;
use crate::launcher::panel::link::{self, Work};
use crate::launcher::panel::testutil::{calls, facts, Fixture, Spec};
use crate::popup::Content;

const VK_RETURN: u32 = 0x0D;

fn commands() -> Fixture {
    Fixture::new(Spec {
        facts: Facts {
            commands: true,
            windows: true,
            ..facts()
        },
        ..Spec::default()
    })
}

fn typed_all(f: &mut Fixture, text: &str) {
    for c in text.chars() {
        f.panel.on_event(Event::Char(c));
    }
    link::take_work();
}

fn window(hwnd: i64, title: &str) -> WinItem {
    WinItem {
        hwnd,
        title: title.to_owned(),
        app: "Notes".to_owned(),
        app_key: None,
        icon: Some(Target::Path("C:\\n\\notes.exe".to_owned())),
        place: String::new(),
        minimized: false,
        elevated: false,
    }
}

fn program() -> ProcItem {
    ProcItem {
        key: "proc:c:\\p\\notepad.exe".to_owned(),
        name: "Notepad".to_owned(),
        image: "notepad.exe".to_owned(),
        path: Some("C:\\p\\notepad.exe".to_owned()),
        procs: vec![ProcRef { pid: 7, created: 1 }],
        memory: Some(1 << 20),
        windows: 1,
        admin: Vec::new(),
    }
}

/// Hands the open panel `data` the way the app's sync does.
fn hand(f: &mut Fixture, edit: impl FnOnce(&mut Data)) {
    let mut data = f.panel.applied.clone();
    link::baseline(data.clone());
    edit(&mut data);
    link::publish(data);
    f.panel.on_external();
}

#[test]
fn a_replayed_enter_on_a_web_row_only_says_to_press_enter_again() {
    let mut f = commands();
    typed_all(&mut f, "?cats");
    calls(|c| c.replayed = true);
    let r = f.panel.on_event(Event::Key(VK_RETURN));
    assert!(!r.close, "the panel stays");
    assert_eq!(
        f.panel.session.view().note,
        Some(Note::PressEnterToRun),
        "and says so"
    );
    assert!(link::take_work().is_empty(), "nothing was opened");
    assert_eq!(calls(|c| c.allowed), 0);
    assert!(!f.panel.gives_foreground());
}

#[test]
fn the_same_enter_not_replayed_opens_the_search() {
    let mut f = commands();
    typed_all(&mut f, "?cats");
    calls(|c| c.replayed = false);
    let r = f.panel.on_event(Event::Key(VK_RETURN));
    assert!(r.close);
    assert_eq!(calls(|c| c.allowed), 1, "the foreground is allowed first");
    assert!(f.panel.gives_foreground());
    let work = link::take_work();
    let [Work::Intents(intents)] = &work[..] else {
        panic!("{work:?}");
    };
    assert!(matches!(&intents[..], [Intent::OpenUrl { url }] if url.contains("cats")));
}

#[test]
fn a_replayed_enter_on_an_app_row_is_an_ordinary_enter() {
    // "Win, chr, Enter" typed fast still starts Chrome.
    let mut f = commands();
    typed_all(&mut f, "notepad");
    calls(|c| c.replayed = true);
    let r = f.panel.on_event(Event::Key(VK_RETURN));
    assert!(r.close);
    let work = link::take_work();
    let [Work::Intents(intents)] = &work[..] else {
        panic!("{work:?}");
    };
    assert!(matches!(intents.last(), Some(Intent::Open { key, .. }) if key == "app:notepad"));
}

#[test]
fn a_repeated_enter_is_never_the_replayed_one() {
    let mut f = commands();
    typed_all(&mut f, "?cats");
    calls(|c| c.replayed = true);
    let r = f.panel.on_event(Event::KeyRepeat(VK_RETURN));
    assert!(!r.close && f.panel.session.view().note != Some(Note::PressEnterToRun));
    assert!(link::take_work().is_empty());
}

#[test]
fn windows_the_launcher_hands_over_are_searched() {
    let mut f = commands();
    hand(&mut f, |d| {
        d.windows = vec![window(1, "Todo list"), window(2, "Todo later")];
    });
    typed_all(&mut f, "todo");
    let v = f.panel.session.view();
    assert_eq!(v.rows[0].section, Section::TopHit);
    assert!(v.rows.iter().any(|r| r.section == Section::Windows));
    // The same list again changes nothing; fewer windows drop their rows.
    hand(&mut f, |d| d.windows = vec![window(1, "Todo list")]);
    assert_eq!(f.panel.session.view().rows.len(), 1);
}

#[test]
fn programs_the_launcher_hands_over_reach_the_session() {
    let mut f = commands();
    typed_all(&mut f, "kill ");
    assert_eq!(f.panel.session.view().note, Some(Note::ReadingProcesses));
    hand(&mut f, |d| d.procs = Some(vec![program()]));
    let v = f.panel.session.view();
    assert_eq!(v.rows[0].section, Section::Processes);
    assert_eq!(v.note, Some(Note::Kill));
}

/// Whether the work the panel left asks for the program names.
fn asks_for_words() -> bool {
    let need = Intent::Need(Need::RunWords);
    link::take_work()
        .iter()
        .any(|w| matches!(w, Work::Intents(i) if i.contains(&need)))
}

#[test]
fn the_run_mode_asks_for_the_program_names_also_when_the_launcher_handed_them_over() {
    let mut f = commands();
    f.panel.on_event(Event::Char('>'));
    assert!(asks_for_words());
    // The names the launcher handed over are its cached ones: the panel asks anyway, and the launcher's cache decides
    // whether they are old enough to be read again.
    let mut f = commands();
    let words = Arc::new(RunWords::default());
    hand(&mut f, |d| d.run_words = Some(Arc::clone(&words)));
    link::take_work();
    f.panel.on_event(Event::Char('>'));
    assert!(asks_for_words(), "asked at every entry of the mode");
}

#[test]
fn a_failure_of_the_kill_mode_becomes_the_note_of_the_session() {
    let mut f = commands();
    typed_all(&mut f, "kill ");
    hand(&mut f, |d| d.procs = Some(vec![program()]));
    link::push_failures(vec![(
        "proc:c:\\p\\notepad.exe".to_owned(),
        "Windows refused to end Notepad.".to_owned(),
    )]);
    f.panel.on_external();
    assert_eq!(
        f.panel.session.view().note,
        Some(Note::EndFailed(
            "Windows refused to end Notepad.".to_owned()
        ))
    );
    assert!(link::take_failures().is_empty(), "taken once");
}
