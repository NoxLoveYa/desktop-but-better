//! The real workers of the commands (`docs/launcher-extras.md` §3.2.3, §3.3.1): the program names of the PATH and
//! `App Paths`, and the process listing. Each runs on a thread of its own that ends with its one answer; none exists
//! while the panel is closed.

use std::sync::Arc;
use std::time::Instant;

use dbb_launcher::run::RunWords;
use dbb_win::run;

use super::system::spawn;
use super::{Mailbox, Msg};

/// `PATHEXT` as Windows has it when the variable is missing.
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// The names the Run command completes: the programs of the PATH a program started now gets (the registry's: this
/// process's own environment is the one it started with, stale after an "environment changed") and the `App Paths`
/// entries. The process's own variables only when the registry gives none.
fn read_words() -> RunWords {
    let path = run::environment_path()
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default();
    let pathext = run::environment_pathext()
        .or_else(|| std::env::var("PATHEXT").ok())
        .unwrap_or_else(|| DEFAULT_PATHEXT.to_owned());
    let mut names = run::program_names(&path, &pathext);
    names.extend(run::app_paths());
    RunWords::new(names)
}

/// Reads the program names on `dbb-launcher-path` and posts [`Msg::RunWords`] (an empty list when the read panics: the
/// history completions still work). Whether the thread started; when it did not, no answer will come.
pub(super) fn spawn_words(mail: Arc<Mailbox>, token: u64) -> bool {
    spawn("dbb-launcher-path", move || {
        let started = Instant::now();
        let words = std::panic::catch_unwind(read_words).unwrap_or_default();
        log::debug!(
            "run words: {} names read in {} ms",
            words.len(),
            started.elapsed().as_millis()
        );
        mail.push(Msg::RunWords {
            token,
            words: Arc::new(words),
        });
    })
}

/// Lists the processes on `dbb-launcher-procs` and posts [`Msg::Procs`], also when the worker fails.
pub(super) fn spawn_procs(mail: Arc<Mailbox>, token: u64) {
    let failed = Arc::clone(&mail);
    let started = spawn("dbb-launcher-procs", move || {
        let started = Instant::now();
        let answer = std::panic::catch_unwind(dbb_win::process::list)
            .map_err(|_| "the listing panicked".to_owned());
        log::debug!(
            "processes: {} listed in {} ms",
            answer.as_ref().map_or(0, Vec::len),
            started.elapsed().as_millis()
        );
        mail.push(Msg::Procs { token, answer });
    });
    if !started {
        failed.push(Msg::Procs {
            token,
            answer: Err("the worker thread did not start".to_owned()),
        });
    }
}
