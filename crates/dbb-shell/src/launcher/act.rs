//! Running the panel's intents (`docs/start-launcher.md` 4.1, 4.2, 6, 7, 10).
//!
//! [`run`] maps each [`Intent`] to one call: open through `apps::launch` (an apps-folder id only ever as
//! `shell:AppsFolder\<id>`, an `ms-settings:` URI only when it starts with that scheme, a Control Panel parsing name or
//! a file by its path), "Show in Explorer", `runas` (file paths only), the clipboard on a worker, the power call on a
//! worker after the panel closed, a usage record, a pin write, a file query. `WindowsStart` is handed back to the app.
//! The calls that leave the process go through [`Runner`], so the tests run nothing for real.

mod extras;
mod real;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Instant;

use dbb_launcher::intent::{Intent, Power, ProcRef, Target};
use dbb_win::session::{PowerAction, PowerError};

pub(super) use real::RealRunner;

use super::catalog::fold_text;
use super::commands::run::RunError;
use super::commands::{Ended, State};
use super::history::History;
use super::path::{is_file_path, kind_of};
use super::pins::Pins;
use super::power::{action_of, PowerState};
use super::sources::{FileIndex, Mailbox, Msg};
use super::AppRequest;
use crate::apps::launch::{Line, Target as LaunchTarget};

/// A file query longer than this is not run (the builder's queries are a few hundred bytes).
const MAX_SQL_BYTES: usize = 4096;
/// The Settings page "Account settings" opens.
const ACCOUNT_URI: &str = "ms-settings:yourinfo";
/// The only scheme of a URI the launcher opens.
const SETTINGS_SCHEME: &str = "ms-settings:";

/// The finished power call's hand-over: a worker calls it with `perform`'s answer.
pub(super) type PowerDone = Box<dyn FnOnce(Result<(), PowerError>) + Send>;

/// The finished run's hand-over: the launch thread calls it with what `ShellExecuteExW` said.
pub(super) type RunDone = Box<dyn FnOnce(Result<(), RunError>) + Send>;

/// The finished end's hand-over: a worker calls it with the processes Windows refused and the listing read after.
pub(super) type EndDone = Box<dyn FnOnce(Ended) + Send>;

/// The calls that leave the process.
pub(super) trait Runner {
    /// Starts `target` (a worker thread; the foreground is allowed first). `app`: it is an app (an `app:` tile, as the
    /// dock's click is), so its first window is brought forward and a failure may name it in the log; anything else
    /// (a file, a Control Panel item, a Settings page) is never named: its path is the user's.
    fn launch(&self, target: LaunchTarget, app: bool);
    /// Starts `target` as administrator (`runas`).
    fn launch_elevated(&self, target: LaunchTarget);
    /// Opens the folder of a file with it selected.
    fn reveal(&self, path: String);
    /// Puts text on the clipboard (a worker).
    fn copy(&self, text: String);
    /// Runs `action` on a worker and calls `done` with the answer.
    fn power(&self, action: PowerAction, done: PowerDone);
    /// Runs a typed line (§3.2.1): on the launch thread the environment is expanded, the line split as Win+R does it
    /// and started in the profile folder, as administrator with `admin`. The foreground is allowed first. `done` gets
    /// the answer.
    fn run_line(&self, line: String, admin: bool, done: RunDone);
    /// Starts one prepared line on the launch thread (a search URL, the hidden `taskkill`); the foreground is allowed
    /// first. `what` names it in the log, which never holds the line.
    fn execute(&self, line: Line, what: &'static str);
    /// The System32 folder (`GetSystemDirectoryW`, never the environment).
    fn system_dir(&self) -> Option<String>;
    /// Posts `WM_CLOSE` to a window.
    fn close_window(&self, hwnd: i64);
    /// Ends the processes on a worker (creation time and deny rules checked again for each), then lists again and
    /// calls `done`.
    fn end_processes(&self, procs: Vec<ProcRef>, done: EndDone);
}

/// What an intent may touch.
pub(super) struct Ctx<'a> {
    pub runner: &'a dyn Runner,
    pub mail: &'a Arc<Mailbox>,
    pub history: &'a mut History,
    pub pins: &'a mut Pins,
    pub power: &'a mut PowerState,
    /// The files worker; `None` while `launcher.file_search` is off.
    pub index: Option<&'a dyn FileIndex>,
    /// The newest file generation asked for.
    pub query_generation: &'a mut u64,
    /// The commands' state: whether they are on, the kill mode's listing and windows.
    pub cmd: &'a mut State,
    pub day: u32,
    pub now: Instant,
    /// `GetTickCount` of this intent: the Enter a failed run is measured from.
    pub tick: u32,
}

/// What `target` opens, or `None` for one the launcher refuses: an empty one, and a URI that is not `ms-settings:`.
/// A pin with arguments starts by its own target so the arguments are kept.
fn target_of(cx: &Ctx, key: &str, launch: &Target) -> Option<LaunchTarget> {
    if let Some(pinned) = cx.pins.target_for(key) {
        return Some(pinned);
    }
    match launch {
        Target::AppsFolder(id) if !id.trim().is_empty() => {
            Some(LaunchTarget::from_aumid(id.clone()))
        }
        Target::Path(path) if !path.trim().is_empty() => {
            Some(LaunchTarget::from_path(path.clone()))
        }
        Target::Uri(uri)
            if uri
                .get(..SETTINGS_SCHEME.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(SETTINGS_SCHEME)) =>
        {
            Some(LaunchTarget::from_path(uri.clone()))
        }
        _ => {
            log::warn!("launcher: nothing to open for a {} item", kind_of(key));
            None
        }
    }
}

/// Starts a power action: now when the panel is closed, else when it closes. A plain action drops a held refusal.
pub(super) fn start_power(cx: &mut Ctx, power: Power, action: PowerAction) {
    if cx.power.may_start(power, action) {
        run_power(cx.runner, cx.mail, power, action);
    }
}

/// Runs a power action on a worker; its answer comes back through the mailbox as [`Msg::Power`].
pub(super) fn run_power(
    runner: &dyn Runner,
    mail: &Arc<Mailbox>,
    power: Power,
    action: PowerAction,
) {
    let mail = Arc::clone(mail);
    runner.power(
        action,
        Box::new(move |result| {
            mail.push(Msg::Power {
                action: power,
                result,
            })
        }),
    );
}

fn file_query(cx: &mut Ctx, generation: u64, sql: String) {
    if sql.is_empty() || sql.len() > MAX_SQL_BYTES {
        log::warn!("launcher: a file query of {} bytes was not run", sql.len());
        return;
    }
    let Some(index) = cx.index else {
        log::debug!("launcher: file query {generation} dropped: file search is off");
        return;
    };
    *cx.query_generation = (*cx.query_generation).max(generation);
    index.query(generation, sql);
    crate::trace::launcher::files_asked(generation);
}

/// Runs one intent. Only `WindowsStart` (and a refusal, later, through the mailbox) comes back to the app.
pub(super) fn run(cx: &mut Ctx, intent: Intent) -> Option<AppRequest> {
    match intent {
        Intent::Open { key, launch } => {
            if let Some(target) = target_of(cx, &key, &launch) {
                cx.runner.launch(target, key.starts_with("app:"));
            }
        }
        Intent::Locate { path } if is_file_path(&path) => cx.runner.reveal(path),
        Intent::RunAsAdmin { path } if is_file_path(&path) => {
            cx.runner.launch_elevated(LaunchTarget::from_path(path));
        }
        Intent::Locate { .. } | Intent::RunAsAdmin { .. } => {
            log::warn!("launcher: a target that is not a file path was refused");
        }
        Intent::Copy { text } => cx.runner.copy(text),
        Intent::Power(power) => {
            cx.power.forget_refusal();
            start_power(cx, power, action_of(power));
        }
        Intent::WindowsStart => return Some(AppRequest::WindowsStart),
        Intent::AccountSettings => cx
            .runner
            .launch(LaunchTarget::from_path(ACCOUNT_URI), false),
        Intent::SetPin { list, tile, on } => cx.pins.set_pin(list, &tile, on),
        Intent::MovePin { from, to } => cx.pins.move_pin(from, to),
        Intent::Picked { query, key } => {
            cx.history
                .record(&fold_text(&query).text, &key, cx.day, cx.now);
        }
        Intent::FileQuery { generation, sql } => file_query(cx, generation, sql),
        // The window and command intents (`launcher-extras.md` §2.4, §3).
        other => extras::run(cx, other),
    }
    None
}
