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

use std::path::PathBuf;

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

/// `%APPDATA%\Microsoft\Windows\Recent\CustomDestinations`.
fn jump_list_dir() -> Option<PathBuf> {
    let appdata = super::process_env("APPDATA").filter(|a| !a.is_empty())?;
    Some(PathBuf::from(appdata).join(r"Microsoft\Windows\Recent\CustomDestinations"))
}

/// The "new window" task of the app with this AUMID or image path, read now from the jump list files. COM must be
/// initialised on the calling thread. `None`: no task matches (the caller starts the app the old way).
pub(super) fn find_new_window(aumid: Option<&str>, image: Option<&str>) -> Option<Task> {
    let tasks = read::tasks_in(&jump_list_dir()?);
    pick::pick_new_window(&tasks, aumid, image, read::load_indirect).cloned()
}

#[cfg(test)]
mod tests;
