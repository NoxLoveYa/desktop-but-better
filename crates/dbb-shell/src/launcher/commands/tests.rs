use std::sync::Arc;

use dbb_config::{Settings, WebEngine};
use dbb_launcher::catalog::Engine;
use dbb_launcher::intent::Intent;
use dbb_win::process::ProcInfo;

use super::*;
use crate::launcher::sources::Msg;
use crate::launcher::testutil::{enabled, Call, Harness};

fn running() -> Harness {
    let mut h = Harness::new(&enabled());
    h.launcher.ui_ready();
    h.launcher.panel_opened();
    h.take_log();
    h
}

fn words(names: &[&str]) -> Arc<RunWords> {
    Arc::new(RunWords::new(names.iter().map(|n| (*n).to_owned())))
}

fn info(pid: u32, image: &str, elevated: bool) -> ProcInfo {
    ProcInfo {
        pid,
        created: u64::from(pid) * 10,
        image: image.into(),
        path: Some(format!(r"C:\apps\{image}")),
        description: None,
        memory: Some(1 << 20),
        elevated,
    }
}

fn r(pid: u32) -> ProcRef {
    ProcRef {
        pid,
        created: u64::from(pid) * 10,
    }
}

fn need(h: &mut Harness, what: Need) {
    h.launcher.execute(Intent::Need(what));
}

fn run(h: &mut Harness, line: &str) {
    h.launcher.execute(Intent::Run {
        line: line.into(),
        admin: false,
    });
}

#[test]
fn the_run_words_are_read_once_and_reused_for_ten_minutes() {
    let mut h = running();
    need(&mut h, Need::RunWords);
    assert_eq!(h.take_log(), ["words 1"]);
    need(&mut h, Need::RunWords);
    assert!(h.take_log().is_empty(), "a read is on its way");
    h.launcher.mail.push(Msg::RunWords {
        token: 1,
        words: words(&["notepad", "cmd"]),
    });
    assert!(h.launcher.on_data());
    assert_eq!(h.launcher.run_words().unwrap().len(), 2);
    h.at(599);
    need(&mut h, Need::RunWords);
    assert!(h.take_log().is_empty(), "younger than ten minutes");
    h.at(601);
    need(&mut h, Need::RunWords);
    assert_eq!(h.take_log(), ["words 2"]);
}

/// A session of a new open, handed the names the launcher holds (as `panel::start` does).
fn session_with_names(h: &Harness) -> dbb_launcher::session::Session {
    let facts = dbb_launcher::catalog::Facts {
        commands: true,
        ..Default::default()
    };
    let catalog = Arc::new(dbb_launcher::catalog::Catalog::default());
    let mut s =
        dbb_launcher::session::Session::new(catalog, Vec::new(), Vec::new(), String::new(), facts);
    s.set_run_words(h.launcher.run_words().expect("names are held"));
    s
}

/// Enters `>` in a session that holds the launcher's names, at `secs`, and runs what it asks. How often it asked.
fn enter_run_mode(h: &mut Harness, secs: u64) -> usize {
    h.at(secs);
    let o = session_with_names(h).text(">", &|c| c.to_string(), 0);
    let ask = Intent::Need(Need::RunWords);
    let asked = o.intents.iter().filter(|i| **i == ask).count();
    for intent in o.intents {
        h.launcher.execute(intent);
    }
    asked
}

#[test]
fn a_session_that_holds_names_still_asks_and_the_cache_reads_them_again_once_they_are_old() {
    let mut h = running();
    need(&mut h, Need::RunWords);
    h.launcher.mail.push(Msg::RunWords {
        token: 1,
        words: words(&["notepad"]),
    });
    h.launcher.on_data();
    h.take_log();
    // Session side: it asks at every entry of `>`, whatever it holds. Cache side: it reads only the old list.
    assert_eq!(enter_run_mode(&mut h, 60), 1);
    assert!(h.take_log().is_empty(), "younger than ten minutes: no read");
    assert_eq!(enter_run_mode(&mut h, 601), 1);
    assert_eq!(h.take_log(), ["words 2"], "ten minutes old: read again");
}

#[test]
fn a_change_of_the_environment_drops_the_words_and_the_answer_on_its_way() {
    let mut h = running();
    need(&mut h, Need::RunWords);
    h.launcher.environment_changed();
    assert!(h.launcher.run_words().is_none());
    h.launcher.mail.push(Msg::RunWords {
        token: 1,
        words: words(&["notepad"]),
    });
    assert!(!h.launcher.on_data(), "the stale answer is dropped");
    assert!(h.launcher.run_words().is_none());
    need(&mut h, Need::RunWords);
    assert_eq!(h.take_log(), ["words 1", "words 3"]);
}

#[test]
fn a_words_worker_that_cannot_start_is_asked_again_at_the_next_need() {
    let mut h = running();
    h.refuse_words.set(true);
    need(&mut h, Need::RunWords);
    h.refuse_words.set(false);
    need(&mut h, Need::RunWords);
    assert_eq!(h.take_log(), ["words 1", "words 2"]);
}

#[test]
fn the_mailbox_drops_a_stale_process_list_by_its_token() {
    let mut h = running();
    need(&mut h, Need::Processes);
    need(&mut h, Need::Processes);
    assert_eq!(h.take_log(), ["procs 1", "procs 2"]);
    h.launcher.mail.push(Msg::Procs {
        token: 1,
        answer: Ok(vec![info(100, "old.exe", false)]),
    });
    assert!(!h.launcher.on_data());
    assert!(h.launcher.procs(Owners::default()).is_none());
    h.launcher.mail.push(Msg::Procs {
        token: 2,
        answer: Ok(vec![info(100, "new.exe", false)]),
    });
    assert!(h.launcher.on_data());
    let items = h.launcher.procs(Owners::default()).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].image, "new.exe");
}

#[test]
fn a_listing_that_failed_is_a_failure_for_the_panel_and_a_closed_panel_forgets_the_list() {
    let mut h = running();
    need(&mut h, Need::Processes);
    h.launcher.mail.push(Msg::Procs {
        token: 1,
        answer: Err("no thread".into()),
    });
    assert!(h.launcher.on_data());
    assert_eq!(h.launcher.take_failures(), [Failure::Read]);
    assert!(h.launcher.take_failures().is_empty());
    need(&mut h, Need::Processes);
    h.launcher.mail.push(Msg::Procs {
        token: 2,
        answer: Ok(vec![info(1, "a.exe", false)]),
    });
    h.launcher.on_data();
    assert!(h.launcher.procs(Owners::default()).is_some());
    h.launcher.panel_closed();
    assert!(h.launcher.procs(Owners::default()).is_none());
}

#[test]
fn a_refused_end_comes_back_as_a_failure_naming_the_program() {
    let mut h = running();
    need(&mut h, Need::Processes);
    h.launcher.mail.push(Msg::Procs {
        token: 1,
        answer: Ok(vec![info(100, "notes.exe", false)]),
    });
    h.launcher.on_data();
    *h.runner.end_refused.borrow_mut() = vec![r(100)];
    *h.runner.end_list.borrow_mut() = vec![info(100, "notes.exe", false)];
    h.launcher.execute(Intent::EndProcesses {
        procs: vec![r(100)],
        force: true,
    });
    assert_eq!(h.runner.calls(), [Call::End(vec![r(100)])]);
    assert!(h.launcher.on_data());
    assert_eq!(
        h.launcher.take_failures(),
        [Failure::Refused {
            key: r"proc:c:\apps\notes.exe".into(),
            name: "notes".into()
        }]
    );
    assert_eq!(
        h.launcher.procs(Owners::default()).unwrap().len(),
        1,
        "the new listing replaced the old one"
    );
}

#[test]
fn a_line_that_started_goes_to_the_history_when_it_is_on() {
    let mut h = running();
    run(&mut h, "notepad x.txt");
    assert!(!h.launcher.on_data(), "nothing for the panel to show");
    assert_eq!(h.launcher.usage().runs(), ["notepad x.txt"]);
    assert!(h.launcher.take_requests().is_empty());
    let mut off = enabled();
    off.launcher.history = false;
    h.launcher.apply_settings(&off);
    run(&mut h, "cmd");
    h.launcher.on_data();
    assert!(h.launcher.usage().runs().is_empty());
}

#[test]
fn a_run_that_failed_reopens_with_its_note_and_a_declined_prompt_says_nothing() {
    let mut h = running();
    h.tick.set(5_000);
    *h.runner.run_answer.borrow_mut() = Err(RunError {
        code: 2,
        file: "nosuch".into(),
    });
    run(&mut h, "nosuch");
    h.launcher.on_data();
    assert_eq!(
        h.launcher.take_requests(),
        [AppRequest::RunFailed {
            line: "nosuch".into(),
            note: "Windows cannot find 'nosuch'.".into(),
            tick: 5_000
        }]
    );
    assert!(
        h.launcher.usage().runs().is_empty(),
        "a failed line is never recorded"
    );
    *h.runner.run_answer.borrow_mut() = Err(RunError {
        code: 1223,
        file: "cmd".into(),
    });
    run(&mut h, "cmd");
    h.launcher.on_data();
    assert!(h.launcher.take_requests().is_empty());
}

#[test]
fn the_commands_do_nothing_while_they_are_off() {
    let mut off = Settings::default();
    off.launcher.enabled = true;
    off.launcher.commands = false;
    let mut h = Harness::new(&off);
    h.launcher.ui_ready();
    h.take_log();
    need(&mut h, Need::RunWords);
    need(&mut h, Need::Processes);
    run(&mut h, "cmd");
    assert!(h.take_log().is_empty());
    assert!(h.runner.calls().is_empty());
    assert!(!h.launcher.facts().commands);
    h.launcher.mail.push(Msg::Procs {
        token: 1,
        answer: Ok(vec![info(1, "a.exe", false)]),
    });
    assert!(!h.launcher.on_data());
    assert!(h.launcher.procs(Owners::default()).is_none());
}

#[test]
fn turning_the_commands_off_drops_the_words_and_the_listing() {
    let mut h = running();
    need(&mut h, Need::RunWords);
    h.launcher.mail.push(Msg::RunWords {
        token: 1,
        words: words(&["notepad"]),
    });
    h.launcher.on_data();
    assert!(h.launcher.run_words().is_some());
    let mut off = enabled();
    off.launcher.commands = false;
    h.launcher.apply_settings(&off);
    assert!(h.launcher.run_words().is_none());
    h.launcher.apply_settings(&enabled());
    assert!(
        h.launcher.run_words().is_none(),
        "read again at the next `>`"
    );
}

#[test]
fn the_facts_carry_the_windows_the_commands_and_the_engine() {
    let mut s = enabled();
    s.launcher.web_engine = WebEngine::Brave;
    let h = Harness::new(&s);
    let f = h.launcher.facts();
    assert!(f.windows && f.commands);
    assert_eq!(f.engine, Engine::Brave);
    s.launcher.windows = false;
    s.launcher.web_engine = WebEngine::Startpage;
    let h = Harness::new(&s);
    assert!(!h.launcher.facts().windows);
    assert_eq!(h.launcher.facts().engine, Engine::Startpage);
}

#[test]
fn a_first_enter_closes_the_windows_of_the_program_and_reads_the_listing_again() {
    use crate::apps::{AppId, SwitchEntry};
    use crate::launcher::testutil::FakeWinEnv;
    let mut h = running();
    need(&mut h, Need::Processes);
    h.launcher.mail.push(Msg::Procs {
        token: 1,
        answer: Ok(vec![info(100, "notes.exe", false)]),
    });
    h.launcher.on_data();
    let mut env = FakeWinEnv::default();
    env.pids.insert(9, vec![100]);
    let entry = SwitchEntry {
        hwnd: 9,
        app: AppId::from_path(r"C:\apps\notes.exe").unwrap(),
        title: String::new(),
        monitor: String::new(),
        minimized: false,
    };
    let owners = Owners::collect(&[entry], &mut env);
    let items = h.launcher.procs(owners).unwrap();
    assert_eq!(items[0].windows, 1);
    h.take_log();
    h.launcher.execute(Intent::EndProcesses {
        procs: vec![r(100)],
        force: false,
    });
    assert_eq!(h.runner.calls(), [Call::Close(9)]);
    assert_eq!(
        h.take_log(),
        ["procs 2"],
        "a program that closed is gone from the next listing"
    );
}

fn notes_entry() -> crate::apps::SwitchEntry {
    use crate::apps::{AppId, SwitchEntry};
    SwitchEntry {
        hwnd: 9,
        app: AppId::from_path(r"C:\apps\notes.exe").unwrap(),
        title: "todo".into(),
        monitor: String::new(),
        minimized: false,
    }
}

#[test]
fn a_feed_builds_the_window_list_and_names_the_programs_of_the_listing() {
    use crate::launcher::testutil::FakeWinEnv;
    let mut h = running();
    let mut env = FakeWinEnv::default();
    env.pids.insert(9, vec![100]);
    h.launcher.feed(&[notes_entry()], &[], &mut env);
    assert_eq!(h.launcher.fed.windows.len(), 1);
    assert!(h.launcher.fed.procs.is_none(), "no listing yet");
    need(&mut h, Need::Processes);
    h.launcher.mail.push(Msg::Procs {
        token: 1,
        answer: Ok(vec![info(100, "notes.exe", false)]),
    });
    assert!(h.launcher.on_data());
    h.launcher.feed(&[notes_entry()], &[], &mut env);
    let programs = h.launcher.fed.procs.clone().expect("the programs");
    assert_eq!(programs.len(), 1);
    assert_eq!(
        programs[0].windows, 1,
        "the model's window counts for its process"
    );
    h.launcher.panel_closed();
    assert!(h.launcher.fed.windows.is_empty() && h.launcher.fed.procs.is_none());
}

#[test]
fn a_feed_with_the_windows_off_lists_none() {
    use crate::launcher::testutil::FakeWinEnv;
    let mut s = enabled();
    s.launcher.windows = false;
    let mut h = Harness::new(&s);
    let mut env = FakeWinEnv::default();
    h.launcher.feed(&[notes_entry()], &[], &mut env);
    assert!(h.launcher.fed.windows.is_empty());
}

#[test]
fn the_feed_is_wanted_while_windows_or_commands_are_on() {
    let mut s = enabled();
    assert!(Harness::new(&s).launcher.feeds());
    s.launcher.windows = false;
    assert!(
        Harness::new(&s).launcher.feeds(),
        "the commands need the programs"
    );
    s.launcher.commands = false;
    assert!(!Harness::new(&s).launcher.feeds());
    s.launcher.windows = true;
    assert!(Harness::new(&s).launcher.feeds());
    s.launcher.enabled = false;
    assert!(!Harness::new(&s).launcher.feeds());
}

#[test]
fn entering_the_kill_mode_again_drops_the_listing_the_session_dropped() {
    let mut h = running();
    need(&mut h, Need::Processes);
    h.launcher.mail.push(Msg::Procs {
        token: 1,
        answer: Ok(vec![info(100, "old.exe", false)]),
    });
    assert!(h.launcher.on_data());
    assert!(h.launcher.procs(Owners::default()).is_some());
    need(&mut h, Need::Processes);
    assert!(
        h.launcher.procs(Owners::default()).is_none(),
        "no stale row can be ended while the new listing is on its way"
    );
    assert!(h.launcher.fed.procs.is_none());
}

#[test]
fn a_failed_run_that_comes_while_the_panel_is_closing_reopens_it_at_its_close() {
    let mut h = running();
    let (line, note) = (
        "nosuch".to_owned(),
        "Windows cannot find 'nosuch'.".to_owned(),
    );
    // The panel that ran the line is still closing (`Closed` not run yet): no open now, and nothing is lost.
    assert!(!h.launcher.reopen_for_run(line.clone(), note.clone(), 7));
    assert!(
        h.launcher.take_run_failure().is_none(),
        "held for no panel yet"
    );
    assert!(h.launcher.take_requests().is_empty());
    h.launcher.panel_closed();
    let again = AppRequest::RunFailed {
        line: line.clone(),
        note: note.clone(),
        tick: 7,
    };
    assert_eq!(
        h.launcher.take_requests(),
        [again],
        "the tick of the Enter stays"
    );
    h.launcher.panel_closed();
    assert!(h.launcher.take_requests().is_empty(), "asked once");
    // The panel is closed: the app opens it at once, with the failure held for it.
    assert!(h.launcher.reopen_for_run(line.clone(), note.clone(), 7));
    assert_eq!(h.launcher.take_run_failure(), Some((line, note)));
}

#[test]
fn a_failed_run_is_held_for_the_next_open_and_shown_once() {
    let mut h = running();
    assert!(h.launcher.take_run_failure().is_none());
    h.launcher.hold_run_failure(
        "nosuchthing".into(),
        "Windows cannot find 'nosuchthing'.".into(),
    );
    assert_eq!(
        h.launcher.take_run_failure(),
        Some((
            "nosuchthing".to_owned(),
            "Windows cannot find 'nosuchthing'.".to_owned()
        ))
    );
    assert!(h.launcher.take_run_failure().is_none());
}

#[test]
fn a_closing_panel_drops_run_words_older_than_ten_minutes() {
    let mut h = running();
    need(&mut h, Need::RunWords);
    h.launcher.mail.push(Msg::RunWords {
        token: 1,
        words: words(&["notepad"]),
    });
    assert!(h.launcher.on_data());
    h.at(599);
    h.launcher.panel_closed();
    assert!(
        h.launcher.run_words().is_some(),
        "young: kept for the next open"
    );
    h.at(601);
    h.launcher.panel_closed();
    assert!(
        h.launcher.run_words().is_none(),
        "old: dropped with the panel"
    );
}
