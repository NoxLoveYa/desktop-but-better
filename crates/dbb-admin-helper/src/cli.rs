//! The helper's command line. Three modes and nothing else: the task runs `--serve`, the settings window's elevated run
//! `--install --sid <SID>` or `--uninstall`. Pure.

use crate::names::is_sid_text;

/// What the program was asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Serve dbb-shell on the pipe (what the scheduled task runs).
    Serve,
    /// Set up for the user `sid` (elevated).
    Install { sid: String },
    /// Remove the setup (elevated).
    Uninstall,
}

/// The mode for `args` (without the program name), `None` for anything else.
pub fn parse(args: &[String]) -> Option<Mode> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["--serve"] => Some(Mode::Serve),
        ["--uninstall"] => Some(Mode::Uninstall),
        ["--install", "--sid", sid] if is_sid_text(sid) => Some(Mode::Install {
            sid: (*sid).to_string(),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
