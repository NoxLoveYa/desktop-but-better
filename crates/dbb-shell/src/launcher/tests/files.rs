use dbb_launcher::catalog::Doc;

use super::*;

fn hit(path: &str) -> FileHit {
    FileHit {
        path: path.into(),
        name: "plan.docx".into(),
        type_text: "Word document".into(),
        modified: 42,
        folder: false,
    }
}

fn query(generation: u64) -> Intent {
    Intent::FileQuery {
        generation,
        sql: format!("SELECT TOP 6 {generation}"),
    }
}

fn answer(h: &mut Harness, generation: u64, answer: Result<Vec<FileHit>, String>) -> bool {
    h.launcher.mail.push(Msg::Files { generation, answer });
    h.launcher.on_data()
}

fn doc(path: &str) -> Doc {
    Doc {
        path: path.into(),
        name: "plan.docx".into(),
        folder: r"C:\Work".into(),
        type_text: "Word document".into(),
        modified: 1,
        is_folder: false,
    }
}

#[test]
fn a_file_query_reaches_the_worker_and_its_answer_becomes_documents() {
    let mut h = running();
    h.launcher.panel_opened();
    assert!(h.launcher.facts().file_search);
    assert_eq!(h.launcher.execute(query(5)), None);
    assert_eq!(
        *h.index.queries.borrow(),
        vec![(5, "SELECT TOP 6 5".to_owned())]
    );
    assert_eq!(h.launcher.files(), None);
    assert!(answer(&mut h, 5, Ok(vec![hit(r"C:\Work\plan.docx")])));
    let (generation, docs) = h.launcher.files().expect("an answer");
    assert_eq!(generation, 5);
    assert_eq!(
        docs,
        vec![Doc {
            path: r"C:\Work\plan.docx".into(),
            name: "plan.docx".into(),
            folder: r"C:\Work".into(),
            type_text: "Word document".into(),
            modified: 42,
            is_folder: false,
        }]
    );
}

#[test]
fn an_answer_of_an_older_generation_changes_nothing() {
    let mut h = running();
    h.launcher.panel_opened();
    h.launcher.execute(query(7));
    h.launcher.execute(query(8));
    assert!(!answer(&mut h, 7, Ok(vec![hit(r"C:\old.docx")])));
    assert_eq!(h.launcher.files(), None);
    assert!(answer(&mut h, 8, Ok(vec![hit(r"C:\new.docx")])));
    assert_eq!(h.launcher.files().unwrap().1[0].path, r"C:\new.docx");
}

#[test]
fn generations_are_not_reset_when_the_panel_closes_and_opens_again() {
    let mut h = running();
    h.launcher.panel_opened();
    h.launcher.execute(query(5));
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    assert!(
        !answer(&mut h, 4, Ok(vec![hit(r"C:\stale.docx")])),
        "an answer of the earlier session is old"
    );
    assert!(!answer(&mut h, 3, Ok(Vec::new())));
    h.launcher.execute(query(9));
    assert!(answer(&mut h, 9, Ok(Vec::new())));
}

#[test]
fn closing_the_panel_releases_the_session_and_drops_the_answer() {
    let mut h = running();
    h.launcher.panel_opened();
    h.launcher.execute(query(1));
    answer(&mut h, 1, Ok(vec![hit(r"C:\a.docx")]));
    assert!(h.launcher.files().is_some());
    h.launcher.panel_closed();
    assert_eq!(h.index.releases.get(), 1);
    assert_eq!(h.launcher.files(), None);
    // An answer that arrives after the close is not kept for the next open.
    assert!(!answer(&mut h, 1, Ok(vec![hit(r"C:\late.docx")])));
    assert_eq!(h.launcher.files(), None);
}

#[test]
fn a_failed_search_gives_an_empty_answer_so_the_section_stays_away() {
    let mut h = running();
    h.launcher.panel_opened();
    h.launcher.execute(query(2));
    assert!(answer(
        &mut h,
        2,
        Err("the WSearch service is stopped".into())
    ));
    assert_eq!(h.launcher.files(), Some((2, Vec::new())));
    assert!(h.launcher.files_error_logged);
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    assert!(!h.launcher.files_error_logged, "one line per open");
}

#[test]
fn with_file_search_off_no_worker_exists_and_no_query_is_run() {
    let mut settings = enabled();
    settings.launcher.file_search = false;
    let mut h = Harness::new(&settings);
    h.launcher.ui_ready();
    h.launcher.panel_opened();
    assert!(!h.take_log().contains(&"index".to_owned()));
    assert!(!h.launcher.facts().file_search);
    h.launcher.execute(query(1));
    assert!(h.index.queries.borrow().is_empty());
}

#[test]
fn switching_file_search_off_drops_the_worker_and_the_answer() {
    let mut h = running();
    h.launcher.panel_opened();
    h.launcher.execute(query(3));
    answer(&mut h, 3, Ok(vec![hit(r"C:\a.docx")]));
    let mut settings = enabled();
    settings.launcher.file_search = false;
    h.launcher.apply_settings(&settings);
    assert_eq!(h.launcher.files(), None);
    assert!(!h.launcher.facts().file_search);
    assert!(!answer(&mut h, 3, Ok(Vec::new())));
}

#[test]
fn the_recent_files_are_read_at_each_open_and_the_answer_replaces_the_list() {
    let mut h = running();
    h.launcher.panel_opened();
    assert!(h.take_log().contains(&"recent 1".to_owned()));
    h.launcher.mail.push(Msg::Recent {
        token: 1,
        docs: vec![doc(r"C:\Work\a.docx")],
    });
    assert!(h.launcher.on_data());
    assert_eq!(h.launcher.recent(), vec![doc(r"C:\Work\a.docx")]);
    // The panel shows the last list at once and the next read swaps in the new one.
    h.launcher.panel_closed();
    assert_eq!(h.launcher.recent().len(), 1);
    h.launcher.panel_opened();
    assert!(h.take_log().contains(&"recent 2".to_owned()));
    h.launcher.mail.push(Msg::Recent {
        token: 1,
        docs: vec![doc(r"C:\stale.docx")],
    });
    assert!(
        !h.launcher.on_data(),
        "the answer of an earlier read is dropped"
    );
    h.launcher.mail.push(Msg::Recent {
        token: 2,
        docs: vec![doc(r"C:\Work\b.docx")],
    });
    assert!(h.launcher.on_data());
    assert_eq!(h.launcher.recent(), vec![doc(r"C:\Work\b.docx")]);
}

#[test]
fn recent_files_off_is_never_read_and_the_section_is_absent() {
    let mut settings = enabled();
    settings.launcher.recent_files = false;
    let mut h = Harness::new(&settings);
    h.launcher.ui_ready();
    h.launcher.panel_opened();
    assert!(!h.take_log().iter().any(|l| l.starts_with("recent")));
    assert!(!h.launcher.facts().recent);
    assert!(h.launcher.recent().is_empty());
}

#[test]
fn recent_files_are_absent_when_windows_does_not_track_them() {
    let mut h = running();
    h.tracking.set(false);
    h.launcher.panel_opened();
    assert!(!h.take_log().iter().any(|l| l.starts_with("recent")));
    assert!(!h.launcher.facts().recent);
    h.tracking.set(true);
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    assert!(h.launcher.facts().recent);
}

#[test]
fn switching_recent_files_off_clears_the_list_and_cancels_the_read_in_flight() {
    let mut h = running();
    h.launcher.panel_opened();
    h.launcher.mail.push(Msg::Recent {
        token: 1,
        docs: vec![doc(r"C:\a.docx")],
    });
    h.launcher.on_data();
    let mut settings = enabled();
    settings.launcher.recent_files = false;
    h.launcher.apply_settings(&settings);
    assert!(h.launcher.recent().is_empty());
    h.launcher.mail.push(Msg::Recent {
        token: 1,
        docs: vec![doc(r"C:\late.docx")],
    });
    assert!(!h.launcher.on_data());
    assert!(h.launcher.recent().is_empty());
}
