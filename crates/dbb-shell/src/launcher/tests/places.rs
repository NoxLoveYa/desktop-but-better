//! The system places in the launcher core: read at each open on a worker (one at a time), joined to the catalog only
//! when they changed, and never lost to an empty answer.

use dbb_launcher::catalog::Kind;

use super::*;

fn recycle_bin(name: &str) -> dbb_win::places::Place {
    dbb_win::places::Place {
        id: "recycle-bin",
        name: name.into(),
        open: "shell:RecycleBinFolder".into(),
        system: true,
        words: vec!["Recycle Bin", "trash"],
    }
}

fn home(name: &str) -> dbb_win::places::Place {
    dbb_win::places::Place {
        id: "home",
        name: name.into(),
        open: r"C:\Users\Ada".into(),
        system: false,
        words: vec!["Home", "profile"],
    }
}

fn deliver_places(h: &mut Harness, epoch: u64, places: Vec<dbb_win::places::Place>) {
    h.launcher.mail.push(Msg::Places {
        epoch,
        places: Arc::new(places),
    });
}

/// How many reads the fake workers were asked for since the last `take_log`.
fn reads(h: &Harness) -> usize {
    h.take_log()
        .iter()
        .filter(|l| l.starts_with("places "))
        .count()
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
fn the_home_folder_is_titled_by_the_shell_and_described_as_the_home_folder() {
    let mut h = running();
    h.launcher.panel_opened();
    let epoch = h.launcher.places_epoch;
    deliver_places(&mut h, epoch, vec![home("Ada")]);
    h.launcher.on_data();
    let c = h.launcher.catalog();
    let e = c
        .entries
        .iter()
        .find(|e| e.key == "place:home")
        .expect("home");
    assert_eq!((e.name.as_str(), e.detail.as_str()), ("Ada", "Home folder"));
}

#[test]
fn an_open_during_a_read_starts_no_second_read_and_the_answer_is_taken() {
    let mut h = running();
    h.launcher.panel_opened();
    let epoch = h.launcher.places_epoch;
    assert_eq!(reads(&h), 1);
    // Two more opens while the worker is still reading: no thread, and the epoch the worker answers to stays.
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    assert_eq!(reads(&h), 0);
    assert_eq!(h.launcher.places_epoch, epoch);
    deliver_places(&mut h, epoch, vec![recycle_bin("Recycle Bin")]);
    assert!(h.launcher.on_data());
    assert!(has_key(&h.launcher.catalog(), "place:recycle-bin"));
    // The answer ended the read: the next open reads again.
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    assert_eq!(reads(&h), 1);
}

#[test]
fn turning_the_launcher_off_and_on_reads_again_and_drops_the_old_answer() {
    let mut h = running();
    h.launcher.panel_opened();
    let old = h.launcher.places_epoch;
    h.take_log();
    h.launcher.apply_settings(&dbb_config::Settings::default());
    h.launcher.apply_settings(&enabled());
    h.launcher.panel_opened();
    assert_eq!(reads(&h), 1);
    assert_ne!(h.launcher.places_epoch, old);
    // The first worker's late answer is dropped, and does not end the read of the second.
    deliver_places(&mut h, old, vec![recycle_bin("Old")]);
    assert!(!h.launcher.on_data());
    assert!(!has_key(&h.launcher.catalog(), "place:recycle-bin"));
    assert!(h.launcher.places_reading);
    let epoch = h.launcher.places_epoch;
    deliver_places(&mut h, epoch, vec![recycle_bin("Recycle Bin")]);
    h.launcher.on_data();
    assert!(has_key(&h.launcher.catalog(), "place:recycle-bin"));
}

#[test]
fn a_read_after_the_launcher_went_off_is_dropped() {
    let mut h = running();
    h.launcher.panel_opened();
    let epoch = h.launcher.places_epoch;
    deliver_places(&mut h, epoch, vec![recycle_bin("Recycle Bin")]);
    h.launcher.on_data();
    assert!(has_key(&h.launcher.catalog(), "place:recycle-bin"));
    h.launcher.apply_settings(&dbb_config::Settings::default());
    assert!(h.launcher.catalog().entries.is_empty());
    assert!(!h.launcher.places_reading);
    deliver_places(&mut h, epoch, vec![recycle_bin("Recycle Bin")]);
    h.launcher.on_data();
    assert!(h.launcher.catalog().entries.is_empty());
}

#[test]
fn an_empty_answer_does_not_replace_the_list_that_is_held() {
    let mut h = running();
    h.launcher.panel_opened();
    let epoch = h.launcher.places_epoch;
    deliver_places(&mut h, epoch, vec![recycle_bin("Recycle Bin")]);
    h.launcher.on_data();
    let c = h.launcher.catalog();
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    let epoch = h.launcher.places_epoch;
    // The shell failed this time: nothing changes, and the read still counts as done.
    deliver_places(&mut h, epoch, Vec::new());
    assert!(!h.launcher.on_data());
    assert!(Arc::ptr_eq(&c, &h.launcher.catalog()));
    assert!(has_key(&h.launcher.catalog(), "place:recycle-bin"));
    assert!(!h.launcher.places_reading);
}
