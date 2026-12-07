//! `dbb-settings.exe`: the glass settings window (docs/visual-design.md 5, docs/shell-design.md 9 W15a). A separate
//! process, so a crash or the weight of egui and winit never touches the bars. Changes are written to `settings.json` as
//! they are made; the shell reloads the file.
//!
//! Usage: `dbb-settings [--page general|appearance|presets|top-bar|dock|pinned|advanced|about] [--monitor secondary]
//! [--scroll-to <points>] [--open-dropdown <row key>]`. A second launch brings the open window to the front (on that
//! page). `--monitor secondary` opens the window on the second monitor, `--scroll-to` scrolls the page and keeps its
//! scroll bar shown and `--open-dropdown dock.hover_effect` opens that row's list (dev switches for desktop checks that
//! must stay off the main monitor and need no input).
//!
//! The window code is in the library (`dbb_settings::app`); this is the entry point.
//!
//! Release builds have no console window; debug builds keep it for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    // No thread holds the apartment for the whole run, and a cached activation factory dies with it.
    dbb_win::apartment::keep_mta_alive();
    dbb_settings::app::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("dbb-settings runs on Windows only");
}
