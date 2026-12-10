//! The jump list **Tasks** of an app, to open a new window the way the Windows taskbar does ("New window" of the dock
//! menu). Many single-instance apps only bring their open window forward when started again; their jump list has a task
//! that asks for a new one (Arc: `--arc-new-window` through its AUMID; Firefox: `firefox.exe -browser`).
//!
//! `read` loads the tasks from `%APPDATA%\Microsoft\Windows\Recent\CustomDestinations\*.customDestinations-ms` with the
//! documented shell link COM objects ([MS-SHLLINK] through `IPersistStream::Load`), finding each entry by the
//! `CLSID_ShellLink` that precedes it and nothing else of the undocumented container layout; `pick` chooses the
//! "new window" task of one app (pure, unit-tested); `run` starts it. Nothing is cached and nothing is read before the
//! user picks the action: the caller is the worker thread of the action, with COM initialised.

mod pick;
mod read;
mod run;

use std::{
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

pub(super) use run::run;

/// One task of a jump list: a shell link with a title.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Task {
    /// The task's name (`System.Title`) as stored; it may be an indirect string, which `pick` resolves for the tasks of
    /// the app it picks for.
    pub(super) title: String,
    /// The target file with environment variables expanded; `None` for a packaged app (an AUMID only).
    pub(super) path: Option<String>,
    pub(super) args: Option<String>,
    pub(super) dir: Option<String>,
    pub(super) aumid: Option<String>,
}

impl Task {
    /// The task for a log line: title, what it starts (path, else AUMID) and its arguments.
    pub(super) fn describe(&self) -> String {
        format!(
            "{:?} (starts {:?}, args {:?})",
            self.title,
            self.path.as_deref().or(self.aumid.as_deref()).unwrap_or(""),
            self.args.as_deref().unwrap_or("")
        )
    }
}

/// Logs at most once in this time why no task matched (a menu click is rare, but a broken match is the same every time).
const NO_MATCH_LOG_EVERY: Duration = Duration::from_secs(10);

fn may_log_no_match() -> bool {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if last.is_some_and(|t| now.duration_since(t) < NO_MATCH_LOG_EVERY) {
        return false;
    }
    *last = Some(now);
    true
}

/// `%APPDATA%\Microsoft\Windows\Recent\CustomDestinations`.
fn jump_list_dir() -> Option<PathBuf> {
    let appdata = super::process_env("APPDATA").filter(|a| !a.is_empty())?;
    Some(PathBuf::from(appdata).join(r"Microsoft\Windows\Recent\CustomDestinations"))
}

/// The index, among `tasks`, of the task that opens a new window of the app with this AUMID or image path: the task
/// [`find_new_window`] would run. The jump list worker of the dock menu asks it to leave that task out of the menu (its
/// own "New window" row already runs it). Pure: the labels of `dbb_win::jumplist` are already resolved.
pub(crate) fn new_window_index(
    aumid: Option<&str>,
    image: Option<&str>,
    tasks: &[dbb_win::jumplist::Destination],
) -> Option<usize> {
    let tasks: Vec<Task> = tasks
        .iter()
        .map(|d| Task {
            title: d.label.clone(),
            path: Some(d.parsing_name.clone()).filter(|p| !p.is_empty()),
            args: d.args.clone(),
            dir: d.dir.clone(),
            aumid: d.aumid.clone(),
        })
        .collect();
    let picked = pick::pick_new_window(&tasks, aumid, image, read::load_indirect)?;
    tasks.iter().position(|t| std::ptr::eq(t, picked))
}

/// The "new window" task of the app with this AUMID or image path, read now from the jump list files. COM must be
/// initialised on the calling thread. `None`: no task matches (the caller starts the app the old way).
pub(super) fn find_new_window(aumid: Option<&str>, image: Option<&str>) -> Option<Task> {
    let tasks = read::tasks_in(&jump_list_dir()?);
    let picked = pick::pick_new_window(&tasks, aumid, image, read::load_indirect).cloned();
    if picked.is_none() && may_log_no_match() {
        log::info!(
            "New window: no jump list task for aumid {aumid:?}, image {image:?}: {}",
            pick::explain_no_match(&tasks, aumid, image, read::load_indirect)
        );
    }
    picked
}

#[cfg(test)]
mod diag;
#[cfg(test)]
mod tests;
