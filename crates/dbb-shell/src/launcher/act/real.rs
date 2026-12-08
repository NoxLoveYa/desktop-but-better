//! The real [`Runner`]: the shell's own launch thread, "Show in Explorer", the clipboard and the power call.

use dbb_win::session::PowerAction;
use dbb_win::{clipboard, session};

use super::{PowerDone, Runner};
use crate::actions::{self, Step};
use crate::apps::launch::{self, allow_foreground, Target};
use crate::apps::pending;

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
}

#[cfg(test)]
mod tests;
