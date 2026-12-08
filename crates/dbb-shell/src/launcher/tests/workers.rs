use std::sync::atomic::Ordering;
use std::time::Duration;

use dbb_launcher::catalog::Kind;
use dbb_launcher::intent::Target;

use super::*;
use crate::launcher::catalog::fold_text;

fn cpl_item(id: &str, name: &str, canonical: Option<&str>) -> CplItem {
    CplItem {
        id: id.into(),
        name: name.into(),
        canonical: canonical.map(Into::into),
    }
}

fn deliver_cpl(h: &mut Harness, items: &[CplItem]) {
    let epoch = h.launcher.cpl_epoch;
    h.launcher.mail.push(Msg::Cpl {
        epoch,
        event: CplEvent::List(Arc::new(items.to_vec())),
    });
}

#[test]
fn a_launcher_that_is_off_starts_nothing_and_shows_nothing() {
    let mut h = Harness::new(&dbb_config::Settings::default());
    h.launcher.ui_ready();
    h.launcher.panel_opened();
    assert!(h.take_log().is_empty());
    assert!(h.launcher.catalog().entries.is_empty());
    assert!(!h.launcher.facts().apps_loaded);
    assert!(!h.launcher.facts().file_search);
    assert!(!h.launcher.on_data());
}

#[test]
fn the_apps_thread_starts_at_ui_ready_and_only_once() {
    let mut h = Harness::new(&enabled());
    assert_eq!(
        h.take_log(),
        ["index", "user"],
        "no apps thread before the first layout"
    );
    h.launcher.ui_ready();
    assert_eq!(h.take_log(), ["apps 1"]);
    h.launcher.ui_ready();
    h.launcher.apply_settings(&enabled());
    assert!(h.take_log().is_empty());
}

#[test]
fn the_control_panel_thread_starts_at_the_first_panel_open() {
    let mut h = running();
    assert!(h.take_log().is_empty());
    h.launcher.panel_opened();
    let log = h.take_log();
    assert!(log.iter().any(|l| l.starts_with("cpl ")), "{log:?}");
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    assert!(!h.take_log().iter().any(|l| l.starts_with("cpl ")));
}

#[test]
fn the_catalog_has_settings_and_actions_before_the_apps_come() {
    let h = running();
    let c = h.launcher.catalog();
    assert!(has_key(&c, "set:ms-settings:display"));
    assert!(has_key(&c, "act:restart"));
    assert!(!c.entries.iter().any(|e| e.kind == Kind::App));
    assert!(!h.launcher.facts().apps_loaded);
}

#[test]
fn an_app_list_rebuilds_the_catalog_and_reports_a_change() {
    let mut h = running();
    let before = h.launcher.catalog();
    deliver_apps(&mut h, &[app("a", "Alpha"), app("b", "Beta")]);
    assert!(h.launcher.on_data());
    let c = h.launcher.catalog();
    assert!(has_key(&c, "app:a") && has_key(&c, "app:b"));
    assert!(h.launcher.facts().apps_loaded);
    assert!(!Arc::ptr_eq(&before, &c));
    assert!(!h.launcher.on_data(), "nothing more to take");
    assert!(
        Arc::ptr_eq(&c, &h.launcher.catalog()),
        "rebuilt only when a source changed"
    );
}

#[test]
fn a_failed_read_is_a_loaded_empty_list_and_the_settings_words_are_still_read() {
    let mut h = running();
    let epoch = h.launcher.apps_epoch;
    h.launcher.mail.push(Msg::Apps {
        epoch,
        event: AppsEvent::Failed("boom".into()),
    });
    assert!(h.launcher.on_data());
    assert!(h.launcher.facts().apps_loaded);
    assert!(!h
        .launcher
        .catalog()
        .entries
        .iter()
        .any(|e| e.kind == Kind::App));
    assert!(has_key(&h.launcher.catalog(), "set:ms-settings:display"));
    assert_eq!(
        h.take_log(),
        [format!("settings {}", h.launcher.words_epoch)]
    );
}

#[test]
fn the_control_panel_thread_waits_for_a_panel_again_after_the_launcher_was_off() {
    let mut h = running();
    h.launcher.panel_opened();
    assert!(h.take_log().iter().any(|l| l.starts_with("cpl ")));
    h.launcher.panel_closed();
    h.launcher.apply_settings(&dbb_config::Settings::default());
    h.take_log();
    h.launcher.apply_settings(&enabled());
    let log = h.take_log();
    assert!(!log.iter().any(|l| l.starts_with("cpl ")), "{log:?}");
    h.launcher.panel_opened();
    assert!(h.take_log().iter().any(|l| l.starts_with("cpl ")));
}

#[test]
fn control_panel_items_join_the_catalog_with_their_kind_and_keywords() {
    let mut h = running();
    h.launcher.panel_opened();
    let id =
        "::{26EE0668-A00A-44D7-9371-BEB064C98683}\\0\\::{74246BFC-4C96-11D0-ABEF-0020AF6B0B7A}";
    deliver_cpl(
        &mut h,
        &[cpl_item(
            id,
            "Device Manager",
            Some("Microsoft.DeviceManager"),
        )],
    );
    assert!(h.launcher.on_data());
    let c = h.launcher.catalog();
    let e = c
        .entries
        .iter()
        .find(|e| e.kind == Kind::ControlPanel)
        .expect("the item");
    assert_eq!(e.detail, "Control Panel");
    assert_eq!(e.launch, Target::Path(id.into()));
    assert_eq!(e.admin_path, None);
    assert!(e.keywords.iter().any(|k| k.text == "manager"));
}

#[test]
fn the_settings_index_is_read_once_after_the_first_app_list() {
    let mut h = running();
    h.launcher.panel_opened();
    assert!(!h.take_log().iter().any(|l| l.starts_with("settings ")));
    deliver_apps(&mut h, &[app("a", "Alpha")]);
    h.launcher.on_data();
    assert_eq!(
        h.take_log(),
        [format!("settings {}", h.launcher.words_epoch)]
    );
    deliver_apps(&mut h, &[app("a", "Alpha"), app("b", "Beta")]);
    h.launcher.on_data();
    assert!(h.take_log().is_empty(), "kept for the session");
}

#[test]
fn the_index_words_become_keywords_of_the_built_in_row() {
    let mut h = running();
    deliver_apps(&mut h, &[]);
    h.launcher.on_data();
    let epoch = h.launcher.words_epoch;
    let mut words = Words::new();
    words.insert("ms-settings:powersleep", vec![fold_text("Charge")]);
    h.launcher.mail.push(Msg::Words {
        epoch,
        words: Arc::new(words),
    });
    assert!(h.launcher.on_data());
    let c = h.launcher.catalog();
    let row = c
        .entries
        .iter()
        .find(|e| e.key == "set:ms-settings:powersleep")
        .unwrap();
    assert!(row.keywords.iter().any(|k| k.text == "charge"));
}

#[test]
fn words_of_another_epoch_are_ignored() {
    let mut h = running();
    deliver_apps(&mut h, &[]);
    h.launcher.on_data();
    let mut words = Words::new();
    words.insert("ms-settings:powersleep", vec![fold_text("ghost")]);
    h.launcher.mail.push(Msg::Words {
        epoch: h.launcher.words_epoch + 5,
        words: Arc::new(words),
    });
    assert!(!h.launcher.on_data());
}

#[test]
fn turning_the_launcher_off_stops_the_workers_and_drops_the_lists() {
    let mut h = running();
    h.launcher.panel_opened();
    deliver_apps(&mut h, &[app("a", "Alpha")]);
    h.launcher.on_data();
    let old_epoch = h.launcher.apps_epoch;
    h.launcher.apply_settings(&dbb_config::Settings::default());
    let mut stopped = vec![
        h.stopped.recv_timeout(Duration::from_secs(5)).unwrap(),
        h.stopped.recv_timeout(Duration::from_secs(5)).unwrap(),
    ];
    stopped.sort_unstable();
    assert_eq!(stopped, ["apps", "cpl"]);
    assert!(h.launcher.catalog().entries.is_empty());
    assert!(!h.launcher.facts().apps_loaded);
    // A worker that was stopped may still call `notify` once: its message is ignored.
    h.launcher.mail.push(Msg::Apps {
        epoch: old_epoch,
        event: AppsEvent::List(Arc::new(vec![app("late", "Late")])),
    });
    h.launcher.on_data();
    assert!(h.launcher.catalog().entries.is_empty());
    assert!(!h.launcher.facts().apps_loaded);
}

#[test]
fn turning_it_on_again_starts_a_new_worker_that_the_old_one_cannot_answer_for() {
    let mut h = running();
    let old_epoch = h.launcher.apps_epoch;
    h.launcher.apply_settings(&dbb_config::Settings::default());
    h.launcher.apply_settings(&enabled());
    assert_ne!(h.launcher.apps_epoch, old_epoch);
    h.launcher.mail.push(Msg::Apps {
        epoch: old_epoch,
        event: AppsEvent::List(Arc::new(vec![app("old", "Old")])),
    });
    deliver_apps(&mut h, &[app("new", "New")]);
    h.launcher.on_data();
    let c = h.launcher.catalog();
    assert!(has_key(&c, "app:new"));
    assert!(!has_key(&c, "app:old"));
}

#[test]
fn the_account_name_starts_as_the_fallback_and_follows_the_worker() {
    let mut h = running();
    assert_eq!(h.launcher.user(), "fallback");
    h.launcher.mail.push(Msg::User("Ada Lovelace".into()));
    assert!(h.launcher.on_data());
    assert_eq!(h.launcher.user(), "Ada Lovelace");
    h.launcher.mail.push(Msg::User("Ada Lovelace".into()));
    assert!(!h.launcher.on_data());
}

#[test]
fn many_results_make_one_post() {
    let mut h = running();
    let before = h.posts.load(Ordering::SeqCst);
    h.launcher.mail.push(Msg::User("a".into()));
    h.launcher.mail.push(Msg::User("b".into()));
    assert_eq!(h.posts.load(Ordering::SeqCst), before + 1);
    h.launcher.on_data();
    h.launcher.mail.push(Msg::User("c".into()));
    assert_eq!(h.posts.load(Ordering::SeqCst), before + 2);
}

fn recycle_bin(name: &str) -> dbb_win::places::Place {
    dbb_win::places::Place {
        id: "recycle-bin",
        name: name.into(),
        open: "shell:RecycleBinFolder".into(),
        system: true,
        words: vec!["Recycle Bin", "trash"],
    }
}

fn deliver_places(h: &mut Harness, epoch: u64, places: Vec<dbb_win::places::Place>) {
    h.launcher.mail.push(Msg::Places {
        epoch,
        places: Arc::new(places),
    });
}

#[test]
fn the_places_are_read_at_each_open_and_join_the_catalog_only_when_they_changed() {
    let mut h = running();
    assert!(!has_key(&h.launcher.catalog(), "place:recycle-bin"));
    h.launcher.panel_opened();
    let epoch = h.launcher.places_epoch;
    assert!(h.take_log().contains(&format!("places {epoch}")));
    deliver_places(&mut h, epoch, vec![recycle_bin("Recycle Bin")]);
    assert!(h.launcher.on_data());
    let c = h.launcher.catalog();
    let e = c
        .entries
        .iter()
        .find(|e| e.key == "place:recycle-bin")
        .expect("the place");
    assert_eq!((e.kind, e.detail.as_str()), (Kind::Place, "System"));
    assert_eq!(e.admin_path, None);
    // The next open reads again; the same answer changes nothing.
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    let epoch = h.launcher.places_epoch;
    assert!(h.take_log().contains(&format!("places {epoch}")));
    deliver_places(&mut h, epoch, vec![recycle_bin("Recycle Bin")]);
    assert!(!h.launcher.on_data());
    assert!(Arc::ptr_eq(&c, &h.launcher.catalog()));
    // A renamed place rebuilds.
    deliver_places(&mut h, epoch, vec![recycle_bin("Corbeille")]);
    assert!(h.launcher.on_data());
    assert!(h
        .launcher
        .catalog()
        .entries
        .iter()
        .any(|e| e.name == "Corbeille"));
}

#[test]
fn an_older_places_read_and_a_read_after_the_launcher_went_off_are_dropped() {
    let mut h = running();
    h.launcher.panel_opened();
    let old = h.launcher.places_epoch;
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    deliver_places(&mut h, old, vec![recycle_bin("Old")]);
    assert!(!h.launcher.on_data());
    assert!(!has_key(&h.launcher.catalog(), "place:recycle-bin"));
    let epoch = h.launcher.places_epoch;
    deliver_places(&mut h, epoch, vec![recycle_bin("Recycle Bin")]);
    h.launcher.on_data();
    assert!(has_key(&h.launcher.catalog(), "place:recycle-bin"));
    h.launcher.apply_settings(&dbb_config::Settings::default());
    assert!(h.launcher.catalog().entries.is_empty());
    deliver_places(&mut h, epoch, vec![recycle_bin("Recycle Bin")]);
    h.launcher.on_data();
    assert!(h.launcher.catalog().entries.is_empty());
}
