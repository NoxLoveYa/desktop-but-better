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

impl Runner for RealRunner {
    fn launch(&self, target: Target) {
        // The user just picked this: the launched app may take the foreground, and an app of the apps folder gets
        // its first window brought forward when it shows up.
        allow_foreground();
        let ids = if target.aumid.is_some() {
            target.app_ids()
        } else {
            Vec::new()
        };
        pending::note_click(ids.clone());
        launch::launch(target, move |result| {
            if result.is_err() {
                pending::cancel(&ids);
            }
            report("launch", result);
        });
    }

    fn launch_elevated(&self, target: Target) {
        allow_foreground();
        launch::launch_elevated(target, |result| report("elevated launch", result));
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
