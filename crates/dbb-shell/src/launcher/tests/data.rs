use std::time::Duration;

use dbb_config::Pin;
use dbb_launcher::usage::Usage;

use super::*;

fn picked(query: &str, key: &str) -> Intent {
    Intent::Picked {
        query: query.into(),
        key: key.into(),
    }
}

fn on_file(h: &Harness) -> Usage {
    let text = std::fs::read_to_string(h.history_path()).expect("the history file");
    Usage::from_json(&text).expect("a readable history")
}

fn pin(path: &str) -> Pin {
    Pin {
        path: Some(path.into()),
        name: Some("P".into()),
        ..Pin::default()
    }
}

fn updates_answer(h: &mut Harness, epoch: u64, answer: Result<bool, String>) -> bool {
    h.launcher.mail.push(Msg::Updates { epoch, answer });
    h.launcher.on_data()
}

fn asked(h: &Harness) -> usize {
    h.log
        .borrow()
        .iter()
        .filter(|l| l.starts_with("updates"))
        .count()
}

#[test]
fn a_pick_is_written_five_seconds_after_the_last_pick_through_the_deadline() {
    let mut h = running();
    let t0 = h.at(100);
    assert_eq!(h.launcher.deadline(), None);
    h.launcher.execute(picked("note", "app:notepad"));
    assert_eq!(h.launcher.deadline(), Some(t0 + Duration::from_secs(5)));
    assert_eq!(h.launcher.usage().learned("note"), Some("app:notepad"));
    h.launcher.on_deadline(t0 + Duration::from_secs(4));
    assert!(!h.history_path().exists());
    h.launcher.on_deadline(t0 + Duration::from_secs(5));
    assert!(h.history_path().exists());
    assert_eq!(h.launcher.deadline(), None);
    assert_eq!(on_file(&h).learned("note"), Some("app:notepad"));
}

#[test]
fn closing_the_panel_makes_the_write_due() {
    let mut h = running();
    h.launcher.panel_opened();
    let t0 = h.at(10);
    h.launcher.execute(picked("note", "app:notepad"));
    let t1 = h.at(11);
    h.launcher.panel_closed();
    assert_eq!(h.launcher.deadline(), Some(t1));
    assert!(t1 < t0 + Duration::from_secs(5));
    h.launcher.on_deadline(t1);
    assert_eq!(on_file(&h).learned("note"), Some("app:notepad"));
}

#[test]
fn files_are_never_learned() {
    let mut h = running();
    h.launcher
        .execute(picked("plan", r"file:C:\Work\plan.docx"));
    assert!(h.launcher.usage().is_empty());
    assert_eq!(h.launcher.deadline(), None);
}

#[test]
fn with_the_history_off_nothing_is_recorded_and_the_file_goes() {
    let mut h = running();
    h.launcher.execute(picked("note", "app:notepad"));
    h.launcher.on_deadline(h.at(60));
    assert!(h.history_path().exists());
    let mut settings = enabled();
    settings.launcher.history = false;
    h.launcher.apply_settings(&settings);
    assert!(!h.history_path().exists());
    assert!(h.launcher.usage().is_empty());
    assert!(!h.launcher.facts().history);
    h.launcher.execute(picked("note", "app:notepad"));
    assert!(h.launcher.usage().is_empty());
    assert_eq!(h.launcher.deadline(), None);
}

#[test]
fn a_waiting_pick_is_written_when_the_launcher_is_dropped() {
    let mut h = running();
    h.launcher.execute(picked("note", "app:notepad"));
    let path = h.history_path();
    let Harness { launcher, .. } = h;
    drop(launcher);
    let text = std::fs::read_to_string(path).expect("flushed by the drop");
    assert_eq!(
        Usage::from_json(&text).unwrap().learned("note"),
        Some("app:notepad")
    );
}

#[test]
fn the_pin_copy_is_written_at_the_first_open_and_only_then() {
    let mut settings = enabled();
    settings.dock.pinned = vec![pin(r"C:\a.exe"), pin(r"C:\b.exe")];
    let mut h = Harness::new(&settings);
    dbb_config::update(&h.settings_path(), |s| *s = settings.clone()).unwrap();
    // The panel builds its session before `panel_opened`: the tiles are already the dock's copy.
    assert_eq!(h.launcher.pins().len(), 2);
    assert_eq!(
        dbb_config::load(&h.settings_path())
            .unwrap()
            .settings
            .launcher
            .pinned,
        None
    );
    h.launcher.panel_opened();
    let saved = dbb_config::load(&h.settings_path()).unwrap().settings;
    assert_eq!(
        saved.launcher.pinned,
        Some(vec![pin(r"C:\a.exe"), pin(r"C:\b.exe")])
    );
    // The lists are apart now: a dock change does not reach the launcher.
    dbb_config::update(&h.settings_path(), |s| {
        s.dock.pinned = vec![pin(r"C:\c.exe")]
    })
    .unwrap();
    h.launcher
        .apply_settings(&dbb_config::load(&h.settings_path()).unwrap().settings);
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    assert_eq!(h.launcher.pins().len(), 2);
    let saved = dbb_config::load(&h.settings_path()).unwrap().settings;
    assert_eq!(saved.launcher.pinned.unwrap().len(), 2);
}

#[test]
fn an_empty_launcher_list_is_not_filled_from_the_dock() {
    let mut settings = enabled();
    settings.dock.pinned = vec![pin(r"C:\a.exe")];
    settings.launcher.pinned = Some(Vec::new());
    let mut h = Harness::new(&settings);
    h.launcher.panel_opened();
    assert!(h.launcher.pins().is_empty());
    assert!(!h.settings_path().exists(), "nothing to write");
}

#[test]
fn a_pin_change_shows_in_the_tiles_at_once() {
    let mut settings = enabled();
    settings.launcher.pinned = Some(vec![pin(r"C:\a.exe")]);
    let mut h = Harness::new(&settings);
    dbb_config::update(&h.settings_path(), |s| *s = settings.clone()).unwrap();
    let tile = h.launcher.pins()[0].clone();
    h.launcher.execute(Intent::SetPin {
        list: dbb_launcher::intent::PinList::Launcher,
        tile,
        on: false,
    });
    assert!(h.launcher.pins().is_empty());
}

#[test]
fn updates_are_asked_at_the_first_open_not_again_within_ten_minutes_and_again_after() {
    let mut h = running();
    h.launcher.panel_opened();
    assert_eq!(asked(&h), 1);
    assert!(!h.launcher.facts().updates_pending);
    assert!(
        !updates_answer(&mut h, 0, Ok(false)),
        "the flag did not change"
    );
    h.launcher.panel_closed();
    h.at(5 * 60);
    h.launcher.panel_opened();
    assert_eq!(asked(&h), 1, "an answer of 5 minutes ago is trusted");
    h.launcher.panel_closed();
    h.at(11 * 60);
    h.launcher.panel_opened();
    assert_eq!(asked(&h), 2);
}

#[test]
fn an_answer_makes_the_update_rows_exist_and_arrives_even_after_the_panel_closed() {
    let mut h = running();
    h.launcher.panel_opened();
    h.launcher.panel_closed();
    assert!(
        updates_answer(&mut h, 0, Ok(true)),
        "kept for the next open"
    );
    assert!(h.launcher.facts().updates_pending);
    h.launcher.panel_opened();
    assert!(h.launcher.facts().updates_pending);
    assert_eq!(asked(&h), 1);
}

#[test]
fn only_one_question_is_in_flight() {
    let mut h = running();
    h.launcher.panel_opened();
    h.launcher.panel_closed();
    h.at(3 * 3600);
    h.launcher.panel_opened();
    assert_eq!(asked(&h), 1, "the first call has not returned");
}

#[test]
fn a_resume_drops_the_answer_and_the_next_open_asks_again() {
    let mut h = running();
    h.launcher.panel_opened();
    updates_answer(&mut h, 0, Ok(true));
    h.launcher.panel_closed();
    h.at(60);
    h.launcher.on_resume();
    assert!(!h.launcher.facts().updates_pending);
    h.launcher.panel_opened();
    assert_eq!(asked(&h), 2);
    assert!(updates_answer(&mut h, 1, Ok(true)));
    assert!(h.launcher.facts().updates_pending);
}

#[test]
fn a_worker_that_cannot_start_leaves_no_call_in_flight() {
    let mut h = running();
    h.refuse_updates.set(true);
    h.launcher.panel_opened();
    assert_eq!(asked(&h), 1);
    h.launcher.panel_closed();
    // The next open asks again instead of waiting for an answer that cannot come.
    h.refuse_updates.set(false);
    h.launcher.panel_opened();
    assert_eq!(asked(&h), 2);
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    assert_eq!(asked(&h), 2, "now one call is in flight");
}

#[test]
fn a_worker_that_failed_answers_and_the_next_ask_is_allowed() {
    let mut h = running();
    h.launcher.panel_opened();
    // What the drop guard of a worker that panicked posts.
    assert!(!updates_answer(
        &mut h,
        0,
        Err("ended without an answer".into())
    ));
    h.at(11 * 60);
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    assert_eq!(asked(&h), 2);
}

#[test]
fn a_failed_question_counts_as_none_pending() {
    let mut h = running();
    h.launcher.panel_opened();
    assert!(!updates_answer(&mut h, 0, Err("access denied".into())));
    assert!(!h.launcher.facts().updates_pending);
}

#[test]
fn a_launcher_that_is_off_never_asks_windows_update() {
    let mut h = Harness::new(&dbb_config::Settings::default());
    h.launcher.panel_opened();
    assert_eq!(asked(&h), 0);
}

#[test]
fn the_facts_follow_the_settings_and_the_system() {
    let mut h = running();
    let f = h.launcher.facts();
    assert!(f.file_search && f.recent && f.history && !f.updates_pending && !f.apps_loaded);
    assert_eq!(f.decimal, ',');
    assert_eq!(f.now_day, 20_000);
    deliver_apps(&mut h, &[app("a", "A")]);
    h.launcher.on_data();
    assert!(h.launcher.facts().apps_loaded);
}
