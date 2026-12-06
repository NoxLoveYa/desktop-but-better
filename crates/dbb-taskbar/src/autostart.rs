//! PURE: the autostart registry entry (docs/shell-design.md 3.5). `dbb --autostart on|off` writes it; only the guard
//! binary touches the registry. The OS call is `os::windows::autostart`.

use std::path::Path;

/// Registry key under HKCU holding the per-user start-up entries.
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Value name of our entry.
pub const VALUE_NAME: &str = "desktop-but-better";

/// The command line stored in the value: the quoted path of `dbb.exe` (so a path with spaces starts correctly).
pub fn run_value(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// `on` / `off` of `--autostart`.
pub fn parse_switch(arg: &str) -> Option<bool> {
    match arg {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
