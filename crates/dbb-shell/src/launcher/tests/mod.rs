//! The launcher core over fake workers: what it starts and when, what it keeps from the mailbox, and what it hands
//! back. Nothing here starts a thread of the system, opens a window or calls `perform`.

mod data;
mod files;
mod power;
mod workers;

use dbb_win::apps_folder::AppsEvent;
use dbb_win::control_panel::CplEvent;
use dbb_win::search_index::FileHit;
use dbb_win::session::PowerError;

use super::*;
use crate::launcher::sources::Msg;
use crate::launcher::testutil::{enabled, Call, Harness};

pub(super) fn app(id: &str, name: &str) -> AppEntry {
    AppEntry {
        id: id.into(),
        name: name.into(),
        target: None,
    }
}

/// The apps worker's list, as the running worker would deliver it.
pub(super) fn deliver_apps(h: &mut Harness, entries: &[AppEntry]) {
    let epoch = h.launcher.apps_epoch;
    h.launcher.mail.push(Msg::Apps {
        epoch,
        event: AppsEvent::List(Arc::new(entries.to_vec())),
    });
}

pub(super) fn keys(c: &Catalog) -> Vec<&str> {
    c.entries.iter().map(|e| e.key.as_str()).collect()
}

pub(super) fn has_key(c: &Catalog, key: &str) -> bool {
    c.entries.iter().any(|e| e.key == key)
}

/// A harness whose launcher is on, with the apps thread started.
pub(super) fn running() -> Harness {
    let mut h = Harness::new(&enabled());
    h.launcher.ui_ready();
    h.take_log();
    h
}
