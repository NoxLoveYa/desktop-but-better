//! What the mailbox delivers (`docs/start-launcher.md` 3, 4.2, 4.5, 5, 7, 7.1): the lists of the workers (apps, Control
//! Panel, places), the file
//! answers, the recent files, the Windows Update answer, the account name, the answer of a power call, the process listing, the run words and the answer of a run, taken on
//! the UI thread's turn. A message of a worker that was stopped (another epoch), an answer of an older file
//! generation and a read that a newer one supersedes are dropped here.

use std::sync::Arc;
use std::time::Instant;

use dbb_launcher::catalog::Doc;
use dbb_launcher::intent::Power;
use dbb_win::apps_folder::AppsEvent;
use dbb_win::control_panel::CplEvent;
use dbb_win::search_index::FileHit;
use dbb_win::session::PowerError;

use super::power;
use super::sources::Msg;
use super::{path, AppRequest, Launcher, WordsState};

impl Launcher {
    /// Drains the mailbox. Whether something the panel shows changed. Call [`Launcher::take_requests`] after it.
    pub(crate) fn on_data(&mut self) -> bool {
        let mut changed = false;
        let mut rebuild = false;
        for msg in self.mail.drain() {
            changed |= self.take(msg, &mut rebuild);
        }
        if rebuild {
            self.rebuild();
        }
        changed || rebuild
    }

    fn take(&mut self, msg: Msg, rebuild: &mut bool) -> bool {
        let now = (self.clock)();
        match msg {
            Msg::Apps { epoch, event } => self.apps_event(epoch, event, rebuild),
            Msg::Cpl { epoch, event } => self.cpl_event(epoch, event, rebuild),
            Msg::Words { epoch, words } if epoch == self.words_epoch && self.cfg.enabled => {
                crate::trace::mark("launcher: Settings words read");
                self.words = words;
                *rebuild = true;
            }
            Msg::Words { .. } => {}
            Msg::Places { epoch, places } => {
                // The read in flight is done: the next open may read again. (A read of an older epoch is dropped
                // and does not end the one in flight.)
                if epoch != self.places_epoch || !self.cfg.enabled {
                    return false;
                }
                self.places_reading = false;
                // Read at every open: the catalog is rebuilt only when a folder moved or a name changed. An empty
                // answer (the shell failed) never replaces a list that is held.
                let keep = places.is_empty() && self.places_list.is_some();
                if !keep && self.places_list.as_ref() != Some(&places) {
                    self.places_list = Some(places);
                    *rebuild = true;
                }
            }
            Msg::Files { generation, answer } => return self.files_answer(generation, answer),
            Msg::Recent { token, docs } => {
                let current = token == self.recent_token && self.recent_on() && self.recent != docs;
                if current {
                    self.recent = docs;
                }
                return current;
            }
            Msg::Updates { epoch, answer } => return self.updates.answered(epoch, answer, now),
            Msg::User(name) => return std::mem::replace(&mut self.user, name.clone()) != name,
            Msg::Power { action, result } => return self.power_result(action, result, now),
            Msg::Procs { token, answer } => return self.procs_answer(token, answer),
            Msg::Ended { refused } => return self.ended(&refused),
            Msg::RunWords { token, words } => {
                return self.cmd.on && self.cmd.words.answered(token, words, now);
            }
            Msg::Ran { line, tick, result } => return self.ran(line, tick, result),
        }
        false
    }

    fn apps_event(&mut self, epoch: u64, event: AppsEvent, rebuild: &mut bool) {
        if epoch != self.apps_epoch {
            return;
        }
        // A failed read is a list that is loaded and empty: the panel stops waiting for apps, and the Settings words
        // (which do not need the apps folder) are still read.
        let list = match event {
            AppsEvent::List(list) => list,
            AppsEvent::Failed(e) => {
                log::warn!("launcher: the apps folder could not be read: {e}");
                Arc::default()
            }
        };
        crate::trace::mark("launcher: apps listed");
        self.apps_list = Some(list);
        *rebuild = true;
        // The Settings index is read once the app list is in.
        if self.words_state == WordsState::Idle {
            self.words_state = WordsState::Reading;
            self.words_epoch = self.next_epoch();
            self.os
                .read_settings(Arc::clone(&self.mail), self.words_epoch);
        }
    }

    fn cpl_event(&mut self, epoch: u64, event: CplEvent, rebuild: &mut bool) {
        if epoch != self.cpl_epoch {
            return;
        }
        match event {
            CplEvent::List(list) => {
                crate::trace::mark("launcher: Control Panel items listed");
                self.cpl_list = Some(list);
                *rebuild = true;
            }
            CplEvent::Failed(e) => log::warn!("launcher: the Control Panel could not be read: {e}"),
        }
    }

    /// A file answer: kept only while the panel is open and for the newest generation asked. An error is one `info`
    /// line per open and an empty answer (the section is not shown).
    fn files_answer(&mut self, generation: u64, answer: Result<Vec<FileHit>, String>) -> bool {
        if !self.open || self.index.is_none() || generation < self.query_generation {
            return false;
        }
        let docs = match answer {
            Ok(hits) => hits.into_iter().map(doc_of).collect(),
            Err(e) => {
                if !std::mem::replace(&mut self.files_error_logged, true) {
                    log::info!("file search unavailable: {e}");
                }
                Vec::new()
            }
        };
        crate::trace::launcher::files_answered(generation);
        self.files = Some((generation, docs));
        true
    }

    /// What `session::perform` said about `action`. A refusal is held for the panel and queued for the app; any other
    /// failure was logged by the worker.
    fn power_result(
        &mut self,
        action: Power,
        result: Result<(), PowerError>,
        now: Instant,
    ) -> bool {
        let Err(error) = result else {
            return false;
        };
        let Some(refusal) = power::refusal_of(action, &error) else {
            return false;
        };
        self.power.refused(refusal.clone(), now);
        self.requests.push(AppRequest::PowerRefused(refusal));
        true
    }

    /// The requests for the app (Windows' Start, a refused power action), oldest first. Call it after
    /// [`Launcher::on_data`] and [`Launcher::execute`].
    pub(crate) fn take_requests(&mut self) -> Vec<AppRequest> {
        std::mem::take(&mut self.requests)
    }
}

/// A file hit as a document.
fn doc_of(hit: FileHit) -> Doc {
    Doc {
        folder: path::folder_of(&hit.path),
        path: hit.path,
        name: hit.name,
        type_text: hit.type_text,
        modified: hit.modified,
        is_folder: hit.folder,
    }
}
