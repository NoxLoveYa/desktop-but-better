//! The Run command's shell side (`docs/launcher-extras.md` §3.2.1, §3.2.4, §3.3.3): what a typed line becomes for
//! `ShellExecuteExW`, what a failure tells the user, and the hidden `taskkill` of an elevated end.

use dbb_launcher::intent::ProcRef;
use dbb_launcher::run::split;

use crate::apps::launch::Line;

/// `ERROR_FILE_NOT_FOUND`.
const NOT_FOUND: u32 = 2;
/// `ERROR_PATH_NOT_FOUND`.
const PATH_NOT_FOUND: u32 = 3;
/// `ERROR_ACCESS_DENIED`.
const ACCESS_DENIED: u32 = 5;
/// `ERROR_NO_ASSOCIATION`.
const NO_ASSOCIATION: u32 = 1155;
/// `ERROR_CANCELLED`: the UAC prompt was declined.
const CANCELLED: u32 = 1223;

/// A run that did not start: the Win32 error and the file the line named (the user's own text, shown to them in the
/// note and never logged).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::launcher) struct RunError {
    pub code: u32,
    pub file: String,
}

/// What `ShellExecuteExW` gets for `line` (§3.2.1): the environment variables expanded, the line split as Win+R does
/// it, the user's profile folder as the working directory. `None` for a line with nothing to run.
pub(in crate::launcher) fn prepare_with(
    line: &str,
    admin: bool,
    dir: Option<String>,
    expand: impl Fn(&str) -> String,
    exists: impl Fn(&str) -> bool,
) -> Option<Line> {
    let parts = split(&expand(line), exists)?;
    Some(Line {
        file: parts.file,
        args: Some(parts.args).filter(|a| !a.is_empty()),
        dir,
        elevated: admin,
        hidden: false,
    })
}

/// [`prepare_with`] over the system: this process's environment and the file system. Call it on the launch thread.
pub(in crate::launcher) fn prepare(line: &str, admin: bool) -> Option<Line> {
    let dir = dbb_win::run::profile_dir();
    let base = dir.clone();
    prepare_with(line, admin, dir, dbb_win::run::expand_env, move |path| {
        dbb_win::run::exists_in(base.as_deref(), path)
    })
}

/// What the user is told when a run failed (§3.2.4); `None` for a declined UAC prompt.
pub(in crate::launcher) fn failure_note(error: &RunError) -> Option<String> {
    let file = &error.file;
    match error.code {
        CANCELLED => None,
        NOT_FOUND | PATH_NOT_FOUND => Some(format!("Windows cannot find '{file}'.")),
        NO_ASSOCIATION => Some(format!("No app is set to open '{file}'.")),
        ACCESS_DENIED => {
            Some("Access denied. Try Ctrl+Shift+Enter to run it as administrator.".to_owned())
        }
        other => Some(format!("Could not run it (error {other}).")),
    }
}

/// The hidden, elevated `<System32>\taskkill.exe /F /PID a /PID b` of §3.3.3. `None` without a process.
pub(in crate::launcher) fn taskkill(system_dir: &str, procs: &[ProcRef]) -> Option<Line> {
    if procs.is_empty() {
        return None;
    }
    let pids: Vec<String> = procs.iter().map(|p| format!("/PID {}", p.pid)).collect();
    Some(Line {
        file: format!("{}\\taskkill.exe", system_dir.trim_end_matches('\\')),
        args: Some(format!("/F {}", pids.join(" "))),
        dir: None,
        elevated: true,
        hidden: true,
    })
}

#[cfg(test)]
mod tests;
