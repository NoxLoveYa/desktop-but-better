//! What setup leaves and what the settings window shows (docs/window-switching.md 2.8). Pure: the window's own code and its
//! tests need no Windows API.

/// Exit codes of the elevated `--install` and `--uninstall` runs, read by the unelevated side and told to the user by
/// [`message_for_exit`].
pub mod exit {
    pub const OK: i32 = 0;
    pub const USAGE: i32 = 2;
    pub const NOT_ELEVATED: i32 = 3;
    pub const OTHER_USER: i32 = 4;
    pub const NO_CLIENT: i32 = 5;
    pub const COPY_FAILED: i32 = 6;
    pub const TASK_FAILED: i32 = 7;
    pub const REMOVE_FAILED: i32 = 8;
    /// The install folder or the installed file can be changed by accounts other than administrators.
    pub const UNSAFE_FOLDER: i32 = 9;
    /// The running helper's file was replaced or changed while it was being installed, or it is on a network location.
    pub const SOURCE_CHANGED: i32 = 10;
    /// Another elevated setup or removal held the setup lock for the whole wait; this run changed nothing.
    pub const BUSY: i32 = 11;
}

/// What the settings window shows for the helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Not set up: no registration or no installed copy.
    Off,
    /// Set up, and the installed copy is the one that ships with this program.
    On,
    /// Set up, but the installed copy differs from the shipped one: switch the setting off and on to update it.
    OutOfDate,
}

/// The status from what was found. `shipped_same`: the installed copy equals the shipped file (`None`: the shipped file
/// cannot be read, so nothing says it is old).
pub fn status_from(registered: bool, installed: bool, shipped_same: Option<bool>) -> Status {
    match (registered && installed, shipped_same) {
        (false, _) => Status::Off,
        (true, Some(false)) => Status::OutOfDate,
        (true, _) => Status::On,
    }
}

/// The sentence for the exit code of an elevated run (empty for success).
pub fn message_for_exit(code: i32, installing: bool) -> String {
    match code {
        exit::OK => String::new(),
        exit::USAGE => "The helper did not understand the request.".into(),
        exit::NOT_ELEVATED => "The helper was not started with administrator rights.".into(),
        exit::OTHER_USER => {
            "Administrator rights came from another account than yours; sign in with an administrator account that approves with a prompt.".into()
        }
        exit::NO_CLIENT => "dbb-shell.exe was not found next to the helper.".into(),
        exit::COPY_FAILED => "The helper could not be copied into the Program Files folder.".into(),
        exit::TASK_FAILED => "The scheduled task for the helper could not be created.".into(),
        exit::REMOVE_FAILED => "The helper could not be removed completely.".into(),
        exit::UNSAFE_FOLDER => "The helper was not installed: the Program Files folder for it can be changed by accounts other than administrators. Fix its permissions (only SYSTEM and Administrators may write there) or delete the folder, then try again.".into(),
        exit::SOURCE_CHANGED => "The helper was not installed: it could not confirm that the file it copies is the one that was started (it was replaced, is in use, or is on a network location). Copy the program to a local folder and try again.".into(),
        exit::BUSY => "Another setup or removal of the helper is still running. Nothing was changed; try again when it has ended.".into(),
        other => format!(
            "The helper's {} failed (exit code {other}).",
            if installing { "setup" } else { "removal" }
        ),
    }
}

#[cfg(test)]
mod tests;
