//! `dbb-settings-glass.exe`: the second settings app, with the glass look (docs/settings-glass.md). The same window code
//! as `dbb-settings.exe` (`dbb_settings::app`), run as the glass flavor: the body follows `glass.*` and the sidebar and
//! cards are glass pieces. Same arguments as `dbb-settings`; a second launch finds this app's own window.
//!
//! Release builds have no console window; debug builds keep it for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    dbb_settings::app::run(dbb_settings::Flavor::Glass)
}

#[cfg(not(windows))]
fn main() {
    eprintln!("dbb-settings-glass runs on Windows only");
}
