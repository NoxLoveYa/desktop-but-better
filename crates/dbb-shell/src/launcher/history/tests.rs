use super::*;
use crate::launcher::testutil::TempDir;

fn history(dir: &TempDir) -> History {
    History::new(Some(dir.path(FILE_NAME)))
}

fn at(base: Instant, secs: u64) -> Instant {
    base + Duration::from_secs(secs)
}

fn on_file(dir: &TempDir) -> Usage {
    let text = std::fs::read_to_string(dir.path(FILE_NAME)).expect("the history file");
    Usage::from_json(&text).expect("a readable history")
}

#[test]
fn a_new_history_is_off_and_records_nothing() {
    let dir = TempDir::new("hist-off");
    let mut h = history(&dir);
    h.record("no", "app:notepad", 10, Instant::now());
    assert!(h.usage().is_empty());
    assert_eq!(h.deadline(), None);
}

#[test]
fn a_pick_is_written_five_seconds_after_the_last_pick() {
    let dir = TempDir::new("hist-write");
    let mut h = history(&dir);
    h.apply(true, true);
    let t0 = Instant::now();
    h.record("note", "app:notepad", 10, t0);
    assert_eq!(h.deadline(), Some(at(t0, 5)));
    h.record("calc", "app:calc", 10, at(t0, 3));
    assert_eq!(h.deadline(), Some(at(t0, 8)));
    h.write_if_due(at(t0, 7));
    assert!(!dir.path(FILE_NAME).exists());
    h.write_if_due(at(t0, 8));
    assert_eq!(h.deadline(), None);
    let written = on_file(&dir);
    assert_eq!(written.learned("note"), Some("app:notepad"));
    assert_eq!(written.learned("calc"), Some("app:calc"));
    assert!(written.weight("app:notepad", 10) > 0.9);
}

#[test]
fn closing_the_panel_makes_a_waiting_pick_due_at_once() {
    let dir = TempDir::new("hist-close");
    let mut h = history(&dir);
    h.apply(true, true);
    let t0 = Instant::now();
    h.close(at(t0, 1));
    assert_eq!(h.deadline(), None);
    h.record("n", "app:notepad", 10, t0);
    h.close(at(t0, 1));
    assert_eq!(h.deadline(), Some(at(t0, 1)));
    h.write_if_due(at(t0, 1));
    assert_eq!(on_file(&dir).learned("n"), Some("app:notepad"));
}

#[test]
fn only_apps_settings_and_control_panel_items_are_recorded() {
    let dir = TempDir::new("hist-keys");
    let mut h = history(&dir);
    h.apply(true, true);
    let now = Instant::now();
    for key in [
        r"file:C:\secret\plan.docx",
        "act:shutdown",
        "calc",
        "recent:x",
        "",
    ] {
        h.record("q", key, 10, now);
    }
    assert!(h.usage().is_empty());
    assert_eq!(h.deadline(), None);
    for key in ["app:a", "set:ms-settings:display", "cpl:::{1}"] {
        h.record("q", key, 10, now);
    }
    assert!(h.usage().weight("app:a", 10) > 0.0);
    assert!(h.usage().weight("set:ms-settings:display", 10) > 0.0);
    assert!(h.usage().weight("cpl:::{1}", 10) > 0.0);
}

#[test]
fn switching_the_history_off_deletes_the_file_clears_the_memory_and_records_nothing() {
    let dir = TempDir::new("hist-delete");
    let mut h = history(&dir);
    h.apply(true, true);
    h.record("n", "app:notepad", 10, Instant::now());
    h.flush();
    assert!(dir.path(FILE_NAME).exists());
    h.apply(true, false);
    assert!(!dir.path(FILE_NAME).exists());
    assert!(h.usage().is_empty());
    assert_eq!(h.deadline(), None);
    h.record("n", "app:notepad", 10, Instant::now());
    assert!(h.usage().is_empty());
    h.apply(true, false);
    // Switched on again: a fresh start, the deleted file is not back.
    h.apply(true, true);
    assert!(h.usage().is_empty());
    assert!(!dir.path(FILE_NAME).exists());
}

#[test]
fn a_history_setting_that_is_off_deletes_the_file_even_in_a_new_run() {
    let dir = TempDir::new("hist-delete-new");
    std::fs::write(
        dir.path(FILE_NAME),
        r#"{"version":1,"items":{},"picks":{}}"#,
    )
    .unwrap();
    let mut h = history(&dir);
    h.apply(false, false);
    assert!(!dir.path(FILE_NAME).exists());
}

#[test]
fn the_history_of_an_earlier_run_is_read_when_the_launcher_is_on() {
    let dir = TempDir::new("hist-read");
    let mut earlier = history(&dir);
    earlier.apply(true, true);
    earlier.record("n", "app:notepad", 10, Instant::now());
    earlier.flush();
    let mut h = history(&dir);
    h.apply(true, true);
    assert_eq!(h.usage().learned("n"), Some("app:notepad"));
}

#[test]
fn with_the_launcher_off_the_memory_is_freed_and_the_file_stays() {
    let dir = TempDir::new("hist-disabled");
    let mut h = history(&dir);
    h.apply(true, true);
    h.record("n", "app:notepad", 10, Instant::now());
    h.apply(false, true);
    assert!(h.usage().is_empty());
    assert!(
        dir.path(FILE_NAME).exists(),
        "the pick that waited was written"
    );
    h.apply(true, true);
    assert_eq!(h.usage().learned("n"), Some("app:notepad"));
}

#[test]
fn a_damaged_file_is_left_alone_until_something_is_picked() {
    let dir = TempDir::new("hist-damaged");
    std::fs::write(dir.path(FILE_NAME), "{not json").unwrap();
    let mut h = history(&dir);
    h.apply(true, true);
    assert!(h.usage().is_empty());
    h.close(Instant::now());
    h.write_if_due(Instant::now() + Duration::from_secs(60));
    h.flush();
    assert_eq!(
        std::fs::read_to_string(dir.path(FILE_NAME)).unwrap(),
        "{not json"
    );
    // The first pick writes, and the unreadable file is kept beside it.
    h.record("n", "app:notepad", 10, Instant::now());
    h.flush();
    assert_eq!(on_file(&dir).learned("n"), Some("app:notepad"));
    assert_eq!(
        std::fs::read_to_string(dir.path("launcher-history.json.bad")).unwrap(),
        "{not json"
    );
}

#[test]
fn a_file_that_cannot_be_opened_now_is_not_damaged() {
    let dir = TempDir::new("hist-open-error");
    // A folder where the file should be: opening it fails with something other than "not found".
    std::fs::create_dir(dir.path(FILE_NAME)).unwrap();
    let mut h = history(&dir);
    h.apply(true, true);
    assert!(!h.damaged);
    assert!(h.usage().is_empty());
}

#[test]
fn when_the_damaged_file_cannot_be_kept_nothing_is_written() {
    let dir = TempDir::new("hist-keep-fails");
    std::fs::write(dir.path(FILE_NAME), "{not json").unwrap();
    // A folder with a file in it where the `.bad` copy goes: the rename fails.
    let bad = dir.path("launcher-history.json.bad");
    std::fs::create_dir(&bad).unwrap();
    std::fs::write(bad.join("x"), "x").unwrap();
    let mut h = history(&dir);
    h.apply(true, true);
    assert!(h.damaged);
    h.record("n", "app:notepad", 10, Instant::now());
    h.flush();
    assert!(h.damaged, "still damaged");
    assert_eq!(
        std::fs::read_to_string(dir.path(FILE_NAME)).unwrap(),
        "{not json"
    );
    // The way is free at the next pick: the new history is written and the old file kept.
    std::fs::remove_dir_all(&bad).unwrap();
    h.record("c", "app:calc", 10, Instant::now());
    h.flush();
    assert!(!h.damaged);
    assert_eq!(on_file(&dir).learned("c"), Some("app:calc"));
    assert_eq!(std::fs::read_to_string(&bad).unwrap(), "{not json");
}

#[test]
fn switching_the_history_off_deletes_the_kept_bad_copy_too() {
    let dir = TempDir::new("hist-delete-bad");
    let bad = dir.path("launcher-history.json.bad");
    std::fs::write(&bad, "{not json").unwrap();
    let mut h = history(&dir);
    h.apply(true, true);
    h.apply(true, false);
    assert!(!bad.exists());
}

#[test]
fn a_file_of_another_version_is_left_alone_too() {
    let dir = TempDir::new("hist-version");
    let other = r#"{"version":2,"items":{"app:a":[1,2]},"picks":{}}"#;
    std::fs::write(dir.path(FILE_NAME), other).unwrap();
    let mut h = history(&dir);
    h.apply(true, true);
    h.flush();
    assert!(h.usage().is_empty());
    assert_eq!(std::fs::read_to_string(dir.path(FILE_NAME)).unwrap(), other);
}

#[test]
fn a_file_over_256_kb_is_refused_and_left_alone() {
    let dir = TempDir::new("hist-big");
    let big = format!(
        r#"{{"version":1,"items":{{}},"picks":{{}},"pad":"{}"}}"#,
        "x".repeat(MAX_BYTES as usize)
    );
    std::fs::write(dir.path(FILE_NAME), &big).unwrap();
    let mut h = history(&dir);
    h.apply(true, true);
    h.flush();
    assert!(h.usage().is_empty());
    assert_eq!(
        std::fs::metadata(dir.path(FILE_NAME)).unwrap().len(),
        big.len() as u64
    );
}

#[test]
fn a_file_exactly_at_the_cap_is_read() {
    let dir = TempDir::new("hist-cap");
    let head = r#"{"version":1,"items":{"app:a":[1,5]},"picks":{},"pad":""#;
    let tail = r#""}"#;
    let pad = "x".repeat(MAX_BYTES as usize - head.len() - tail.len());
    let text = format!("{head}{pad}{tail}");
    assert_eq!(text.len() as u64, MAX_BYTES);
    std::fs::write(dir.path(FILE_NAME), &text).unwrap();
    let mut h = history(&dir);
    h.apply(true, true);
    assert!(h.usage().weight("app:a", 5) > 0.9);
}

#[test]
fn without_a_folder_nothing_is_read_or_written() {
    let mut h = History::new(None);
    h.apply(true, true);
    h.record("n", "app:notepad", 10, Instant::now());
    h.flush();
    assert!(h.usage().weight("app:notepad", 10) > 0.0);
    h.apply(true, false);
}

#[test]
fn a_run_line_is_written_with_the_picks_and_read_back() {
    let dir = TempDir::new("hist-run");
    let mut h = history(&dir);
    h.apply(true, true);
    let t0 = Instant::now();
    h.record_run("notepad x.txt", t0);
    h.record_run("cmd /k ver", t0);
    h.record_run("NOTEPAD X.TXT", t0);
    assert_eq!(h.deadline(), Some(at(t0, 5)));
    h.write_if_due(at(t0, 5));
    assert_eq!(on_file(&dir).runs(), ["cmd /k ver", "NOTEPAD X.TXT"]);
}

#[test]
fn run_lines_are_forgotten_one_by_one_and_never_recorded_with_the_history_off() {
    let dir = TempDir::new("hist-run-off");
    let mut h = history(&dir);
    let t0 = Instant::now();
    h.record_run("notepad", t0);
    assert!(h.usage().runs().is_empty());
    assert_eq!(h.deadline(), None);
    h.apply(true, true);
    h.record_run("notepad", t0);
    h.record_run("cmd", t0);
    h.flush();
    h.forget_run("Notepad", at(t0, 1));
    assert_eq!(h.usage().runs(), ["cmd"]);
    assert_eq!(h.deadline(), Some(at(t0, 6)));
    h.apply(true, false);
    assert!(h.usage().runs().is_empty());
    assert!(!dir.path(FILE_NAME).exists(), "the runs go with the file");
}
