//! PURE state-file model: parse and serialize, startup selection, restore rule, build floor check
//! (docs/taskbar-hide-restore.md 6.1, 6.7, section 14). Build step 2. No OS calls; compiles and tests on any OS.

use crate::{Error, Result};

/// The only `format=` value this build reads and writes (6.1).
pub const STATE_FORMAT: u32 = 1;

/// Minimum Windows build `dbb` hides the taskbar on: 26100 (24H2), decision D1 (section 14).
pub const MIN_BUILD: u32 = 26100;

/// Contents of `taskbar-state.txt` (6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateFile {
    /// Process id of the instance that wrote the file.
    pub pid: u32,
    /// Creation time of that process (`FILETIME` as u64), protects against PID reuse.
    pub pid_created: u64,
    /// The auto-hide value to put back on restore (6.1, 6.7).
    pub restore_autohide: bool,
}

/// Parses the state file text. Unknown keys are ignored. A missing or wrong `format`, a missing known key, an
/// unparsable value or a line without `=` is an [`Error::StateFile`]. A repeated key: the last one wins.
pub fn parse(text: &str) -> Result<StateFile> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut format = None;
    let mut pid = None;
    let mut pid_created = None;
    let mut restore = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| Error::StateFile(format!("line without '=': {line:?}")))?;
        let (key, value) = (key.trim(), value.trim());
        match key {
            "format" => format = Some(num::<u32>(key, value)?),
            "pid" => pid = Some(num::<u32>(key, value)?),
            "pid_created" => pid_created = Some(num::<u64>(key, value)?),
            "restore_autohide" => {
                restore = Some(match value {
                    "0" => false,
                    "1" => true,
                    _ => {
                        return Err(Error::StateFile(format!(
                            "restore_autohide must be 0 or 1, got {value:?}"
                        )))
                    }
                })
            }
            _ => {}
        }
    }
    match format {
        Some(STATE_FORMAT) => {}
        Some(other) => return Err(Error::StateFile(format!("unsupported format {other}"))),
        None => return Err(Error::StateFile("missing key: format".into())),
    }
    Ok(StateFile {
        pid: pid.ok_or_else(|| Error::StateFile("missing key: pid".into()))?,
        pid_created: pid_created
            .ok_or_else(|| Error::StateFile("missing key: pid_created".into()))?,
        restore_autohide: restore
            .ok_or_else(|| Error::StateFile("missing key: restore_autohide".into()))?,
    })
}

fn num<T: std::str::FromStr>(key: &str, value: &str) -> Result<T> {
    value
        .parse()
        .map_err(|_| Error::StateFile(format!("{key}: not a number: {value:?}")))
}

/// The file text for `s`, in the layout of 6.1 (the caller writes it atomically).
pub fn serialize(s: &StateFile) -> String {
    format!(
        "format={STATE_FORMAT}\npid={}\npid_created={}\nrestore_autohide={}\n",
        s.pid,
        s.pid_created,
        u8::from(s.restore_autohide)
    )
}

/// Result of the startup selection (6.1). The caller logs and rewrites the file with its own pid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Startup {
    /// No state file: clean start. `restore_autohide` is the current auto-hide bit.
    Fresh { restore_autohide: bool },
    /// The file names a live process: exit without changes.
    AnotherInstance,
    /// Previous run ended uncleanly: adopt the file by the restore rule. The caller logs `warn`
    /// "recovered from unclean exit".
    Recovered { restore_autohide: bool },
    /// The file could not be parsed: use the current state. The caller logs `error`.
    Corrupt { restore_autohide: bool },
}

impl Startup {
    /// The value to record as `restore_autohide`, or `None` when this instance must exit.
    pub fn restore_autohide(self) -> Option<bool> {
        match self {
            Startup::Fresh { restore_autohide }
            | Startup::Recovered { restore_autohide }
            | Startup::Corrupt { restore_autohide } => Some(restore_autohide),
            Startup::AnotherInstance => None,
        }
    }
}

/// Startup selection table of 6.1.
///
/// - `file`: the state file text, `None` when the file is absent.
/// - `current`: the current `ABM_GETSTATE` auto-hide bit.
/// - `process_created`: creation time of the live process with the given pid, `None` when no such process exists or
///   it cannot be queried. Only called when the file parses. A different creation time means PID reuse: the process
///   in the file is gone.
pub fn select_startup(
    file: Option<&str>,
    current: bool,
    process_created: impl FnOnce(u32) -> Option<u64>,
) -> Startup {
    let Some(text) = file else {
        return Startup::Fresh {
            restore_autohide: current,
        };
    };
    let Ok(state) = parse(text) else {
        return Startup::Corrupt {
            restore_autohide: current,
        };
    };
    if process_created(state.pid) == Some(state.pid_created) {
        Startup::AnotherInstance
    } else {
        Startup::Recovered {
            restore_autohide: restore_value(state.restore_autohide, current),
        }
    }
}

/// Restore rule (6.7): the auto-hide value every restore path puts back, `restore_autohide && current`. While `dbb`
/// holds auto-hide on, a user can only have changed it to off, and off wins.
pub fn restore_value(restore_autohide: bool, current: bool) -> bool {
    restore_autohide && current
}

/// Build floor check (section 14): `build >= 26100`, so 26100, 26200, 26300 and 28000 pass.
pub fn build_supported(build: u32) -> bool {
    build >= MIN_BUILD
}

#[cfg(test)]
mod tests;
