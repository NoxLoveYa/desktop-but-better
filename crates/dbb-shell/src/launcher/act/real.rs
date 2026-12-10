//! The real [`Runner`]: the shell's own launch thread, "Show in Explorer", the clipboard, the power call, the run
//! lines, `WM_CLOSE` and the end of processes.

use dbb_launcher::intent::ProcRef;
use dbb_win::process::{self, EndError};
use dbb_win::session::PowerAction;
use dbb_win::{clipboard, session};

use super::{EndDone, PowerDone, RunDone, Runner};
use crate::actions::{self, Step};
use crate::apps::launch::{self, allow_foreground, Line, Target};
use crate::apps::{focus, pending};
use crate::launcher::commands::run::{self, RunError};
use crate::launcher::commands::Ended;

/// `ERROR_FILE_NOT_FOUND`: the answer for a line with nothing to run.
const ERROR_FILE_NOT_FOUND: u32 = 2;
/// `ERROR_CANCELLED`: the UAC prompt was declined.
const ERROR_CANCELLED: u32 = 1223;

/// What the launcher does for real.
pub(in crate::launcher) struct RealRunner;

/// Runs `body` on a thread named `name`; a thread that cannot start is one `warn` line.
fn spawn(name: &str, body: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(body) {
        log::warn!("{name}: cannot start the worker thread: {e}");
    }
}

fn report(what: &str, result: Result<(), String>) {
    if let Err(e) = result {
        log::warn!("launcher: {what} failed: {e}");
    }
}

/// `error` with every `secret` in it (a user's file path, which `launch::launch` puts in its error text) replaced.
fn without(error: String, secret: Option<&str>) -> String {
    match secret.filter(|s| !s.is_empty()) {
        Some(secret) => error.replace(secret, "<path>"),
        None => error,
    }
}

/// What the dock's click does for an app launched by a path or an AUMID: the identities to bring a first window forward
/// for. Only an app is noted: a file, a Control Panel item or a Settings page has no window of its own to wait for.
fn noted_ids(target: &Target, app: bool) -> Vec<crate::apps::AppId> {
    if app {
        target.app_ids()
    } else {
        Vec::new()
    }
}

/// The path of `target` a failure may not name: any path that is not an app's.
fn private_path(target: &Target, app: bool) -> Option<String> {
    target.path.clone().filter(|_| !app)
}

impl Runner for RealRunner {
    fn launch(&self, target: Target, app: bool) {
        // The user just picked this: the launched app may take the foreground, and an app gets its first window
        // brought forward when it shows up.
        allow_foreground();
        let ids = noted_ids(&target, app);
        let private = private_path(&target, app);
        pending::note_click(ids.clone());
        launch::launch(target, move |result| {
            if result.is_err() {
                pending::cancel(&ids);
            }
            report("launch", result.map_err(|e| without(e, private.as_deref())));
        });
    }

    fn launch_elevated(&self, target: Target) {
        allow_foreground();
        // Only a file path comes here, and it need not be an app's: the error text never names it.
        let path = target.path.clone();
        launch::launch_elevated(target, move |result| {
            report(
                "elevated launch",
                result.map_err(|e| without(e, path.as_deref())),
            );
        });
    }

    fn reveal(&self, path: String) {
        actions::perform(&[Step::Reveal(path)], None);
    }

    fn copy(&self, text: String) {
        spawn("dbb-launcher-copy", move || {
            report("copy", clipboard::set_text(&text));
        });
    }

    fn power(&self, action: PowerAction, done: PowerDone) {
        spawn("dbb-launcher-power", move || {
            let result = session::perform(action);
            if let Err(e) = &result {
                log::warn!("launcher: {action:?} did not start: {e}");
            }
            done(result);
        });
    }

    fn run_line(&self, line: String, admin: bool, done: RunDone) {
        allow_foreground();
        spawn("dbb-launch-run", move || {
            let result = match run::prepare(&line, admin) {
                Some(prepared) => launch::execute_line(&prepared).map_err(|code| RunError {
                    code,
                    file: prepared.file,
                }),
                None => Err(RunError {
                    code: ERROR_FILE_NOT_FOUND,
                    file: line,
                }),
            };
            done(result);
        });
    }

    fn execute(&self, line: Line, what: &'static str) {
        allow_foreground();
        spawn("dbb-launch-line", move || {
            match launch::execute_line(&line) {
                Ok(()) => {}
                // The UAC prompt was declined.
                Err(ERROR_CANCELLED) => log::debug!("launcher: {what}: cancelled"),
                Err(code) => log::warn!("launcher: {what} failed: error {code}"),
            }
        });
    }

    fn system_dir(&self) -> Option<String> {
        dbb_win::run::system_dir()
    }

    fn close_window(&self, hwnd: i64) {
        focus::close(hwnd as isize);
    }

    fn end_processes(&self, procs: Vec<ProcRef>, done: EndDone) {
        spawn("dbb-launcher-end", move || {
            let refused = procs
                .iter()
                .filter(|p| match process::end(p.pid, p.created) {
                    Ok(()) | Err(EndError::Gone) => false,
                    Err(e) => {
                        log::debug!("launcher: a process was not ended: {e:?}");
                        true
                    }
                })
                .copied()
                .collect();
            done(Ended {
                refused,
                list: process::list(),
            });
        });
    }
}

#[cfg(test)]
mod tests;
