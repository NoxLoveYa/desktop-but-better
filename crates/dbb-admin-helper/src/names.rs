//! The names the helper, dbb-shell and dbb-settings agree on. Pure.

/// The Task Scheduler task that starts the helper elevated.
pub const TASK_NAME: &str = "desktop-but-better admin helper";

/// The helper's file name, in the install folder and next to `dbb-shell.exe`.
pub const HELPER_EXE: &str = "dbb-admin-helper.exe";

/// The file the copy is written to first, in the install folder, and renamed to [`HELPER_EXE`] when it is complete.
pub const STAGED_EXE: &str = "dbb-admin-helper.exe.new";

/// The client the helper serves, next to the helper's source folder.
pub const CLIENT_EXE: &str = "dbb-shell.exe";

/// The install folder under `%ProgramFiles%` (admin-only write; the inherited permissions are kept).
pub const INSTALL_DIR: &str = "desktop-but-better";

/// The registration the elevated setup writes into the install folder: which `dbb-shell.exe` and which user the helper
/// serves. Written last, so its presence means the setup finished.
pub const REGISTRATION_FILE: &str = "admin-helper.cfg";

/// The file the setup writes the task definition to, inside the install folder (never a folder the user can write: the
/// task runs elevated, so a swapped definition would run anything).
pub const TASK_FILE: &str = "admin-helper-task.xml";

/// Whether `sid` looks like a SID string (`S-1-5-21-...`): only what a pipe name and a task file may carry.
pub fn is_sid_text(sid: &str) -> bool {
    let Some(rest) = sid.strip_prefix("S-1-") else {
        return false;
    };
    sid.len() <= 184
        && rest
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

/// The pipe of a user: `\\.\pipe\dbb-admin-helper-<SID>`. `None` for text that is not a SID.
pub fn pipe_name(sid: &str) -> Option<String> {
    is_sid_text(sid).then(|| format!(r"\\.\pipe\dbb-admin-helper-{sid}"))
}

#[cfg(test)]
mod tests;
