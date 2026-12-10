//! The launcher's commands (`docs/launcher-extras.md` §3): the state the shell keeps for the run words and the kill
//! mode, and what the panel's sync reads from it. The reads run on workers (`sources`), the intents in `act`.
//!
//! Everything here is idle while the panel is closed: the listing and the owners go with the panel, the program names
//! stay (a few hundred KB at most) and are read again only when older than ten minutes.

pub(super) mod procs;
pub(super) mod run;
pub(super) mod words;

use std::sync::Arc;

use dbb_launcher::catalog::{Engine, ProcItem};
use dbb_launcher::intent::{Need, ProcRef};
use dbb_launcher::run::RunWords;
use dbb_win::process::ProcInfo;

use super::{AppRequest, Launcher};
pub(crate) use procs::{Failure, Owners};
use run::RunError;

/// `launcher.web_engine` as the launcher's engine.
pub(super) fn engine_of(engine: dbb_config::WebEngine) -> Engine {
    use dbb_config::WebEngine;
    match engine {
        WebEngine::DuckDuckGo => Engine::DuckDuckGo,
        WebEngine::Google => Engine::Google,
        WebEngine::Bing => Engine::Bing,
        WebEngine::Brave => Engine::Brave,
        WebEngine::Startpage => Engine::Startpage,
    }
}

/// What an end of processes left: the processes Windows refused, and the listing read after it.
pub(in crate::launcher) struct Ended {
    pub refused: Vec<ProcRef>,
    pub list: Vec<ProcInfo>,
}

/// The shell's state of the commands.
#[derive(Default)]
pub(super) struct State {
    /// `launcher.commands` (and the launcher is on): nothing runs, reads or ends while it is off.
    pub on: bool,
    pub words: words::Cache,
    pub procs: procs::Procs,
    /// Failures the panel has not taken yet.
    pub failures: Vec<Failure>,
    /// A run that failed, for the panel that opens next to show: the line and the note (§3.2.4).
    pub run_failure: Option<(String, String)>,
    /// A failed run that came while the panel that ran it was still closing: the line, the note and the tick of the
    /// Enter. `panel_closed` asks for the reopen again then.
    pub deferred_run: Option<(String, String, u32)>,
}

impl Launcher {
    /// A read the session asked for when it entered a command mode (`Intent::Need`): one worker, started now.
    pub(super) fn need(&mut self, need: Need) {
        if !self.cmd.on {
            return;
        }
        let mail = Arc::clone(&self.mail);
        match need {
            Need::Processes => {
                let token = self.cmd.procs.begin();
                self.os.read_procs(mail, token);
            }
            Need::RunWords => {
                let Some(token) = self.cmd.words.ask((self.clock)()) else {
                    return;
                };
                if !self.os.read_run_words(mail, token) {
                    self.cmd.words.not_started();
                }
            }
        }
    }

    /// The program names for the run mode's completions, once read; give them to the session (`set_run_words`) when
    /// they differ from the ones it holds (`Arc::ptr_eq`).
    pub(crate) fn run_words(&self) -> Option<Arc<RunWords>> {
        self.cmd.words.words().filter(|_| self.cmd.on)
    }

    /// The programs of the newest listing with the names and window counts of `owners` (the window model's view, taken
    /// by the app with [`Owners::collect`]); `None` before a listing came. Call it with the owners at each panel open,
    /// on a tracker turn while the kill mode is on, and after [`Launcher::on_data`] said something changed.
    pub(crate) fn procs(&mut self, owners: Owners) -> Option<Vec<ProcItem>> {
        if !self.cmd.on {
            return None;
        }
        self.cmd.procs.set_owners(owners);
        self.cmd.procs.items()
    }

    /// The failures of the kill mode since the last call (`Session::end_failed`).
    pub(crate) fn take_failures(&mut self) -> Vec<Failure> {
        std::mem::take(&mut self.cmd.failures)
    }

    /// The PATH or `App Paths` may have changed (`WM_SETTINGCHANGE "Environment"`): the program names are dropped and
    /// read again at the next `>`.
    pub(crate) fn environment_changed(&mut self) {
        self.cmd.words.environment_changed();
    }

    /// The app is to reopen the panel for a run that failed: the next panel to open shows `line` and `note`.
    pub(crate) fn hold_run_failure(&mut self, line: String, note: String) {
        self.cmd.run_failure = Some((line, note));
    }

    /// A run failed and the user did nothing since `tick`. `true`: the panel is closed, the failure is held and the app
    /// opens it now. `false`: the panel that ran the line is still closing (its close motion, up to its `Closed`):
    /// an open call would do nothing, so the failure waits and [`Launcher::panel_closed`] asks again.
    pub(crate) fn reopen_for_run(&mut self, line: String, note: String, tick: u32) -> bool {
        if self.open {
            self.cmd.deferred_run = Some((line, note, tick));
            return false;
        }
        self.hold_run_failure(line, note);
        true
    }

    /// The failed run that waited for its panel's close asks for the reopen again (once), as the request of the run.
    pub(super) fn ask_deferred_run(&mut self) {
        if let Some((line, note, tick)) = self.cmd.deferred_run.take() {
            let request = AppRequest::RunFailed { line, note, tick };
            self.requests.push(request);
        }
    }

    /// The failed run the opening panel shows, once; also called by the app after an open to drop one no panel took.
    pub(crate) fn take_run_failure(&mut self) -> Option<(String, String)> {
        self.cmd.run_failure.take()
    }

    /// The answer of a process listing. Whether the panel shows something new.
    pub(super) fn procs_answer(
        &mut self,
        token: u64,
        answer: Result<Vec<ProcInfo>, String>,
    ) -> bool {
        if !self.cmd.on {
            return false;
        }
        match answer {
            Ok(list) => {
                crate::trace::mark("launcher: processes listed");
                self.cmd.procs.answered(token, list)
            }
            Err(e) => {
                if !self.cmd.procs.is_current(token) {
                    return false;
                }
                log::warn!("launcher: the processes could not be listed: {e}");
                self.cmd.failures.push(Failure::Read);
                true
            }
        }
    }

    /// Windows refused to end `refused` (the list the end acted on is still the held one).
    pub(super) fn ended(&mut self, refused: &[ProcRef]) -> bool {
        let failures = self.cmd.procs.refused(refused);
        let changed = !failures.is_empty();
        self.cmd.failures.extend(failures);
        changed
    }

    /// The answer of a run: a line that started goes to the history, a failure becomes a request for the app (the
    /// reopen of §3.2.4, only when the user did nothing since `tick`, the Enter).
    pub(super) fn ran(&mut self, line: String, tick: u32, result: Result<(), RunError>) -> bool {
        let error = match result {
            Ok(()) => {
                self.history.record_run(&line, (self.clock)());
                return false;
            }
            Err(error) => error,
        };
        log::info!("launcher: run failed: error {}", error.code);
        let Some(note) = run::failure_note(&error) else {
            return false;
        };
        self.requests
            .push(AppRequest::RunFailed { line, note, tick });
        true
    }
}

#[cfg(test)]
mod tests;
