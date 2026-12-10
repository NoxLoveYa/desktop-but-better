//! `dbb-shell.exe`: the UI process of desktop-but-better (docs/shell-design.md 3 and 4): a top bar on every monitor
//! and one dock, as app bars. Started by the guard as `dbb-shell.exe --guard <hwnd>`, or by a developer as
//! `--standalone` (no guard, the Windows taskbar stays). W4a is the skeleton: windows, placement, reservation,
//! monitors, fullscreen, settings watch and the guard link; the glass and the content come in later packages.
// Release builds open no console window (the log goes to its file).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accent;
mod actions;
mod anim;
mod app;
mod appbar;
mod apps;
mod backdrop_timer;
mod bar;
mod battery;
mod bluetooth;
mod clock;
mod corners;
mod display;
mod dock;
mod fullscreen;
mod glass_window;
mod guard;
mod idle_inbox;
mod keyboard;
mod launcher;
mod logger;
mod media;
mod memtrace;
mod menu;
mod menus;
mod microphone;
mod monitors;
mod msgs;
mod network;
mod popover;
mod popup;
mod recycle;
mod reentry;
mod refraction_triggers;
mod settings_watch;
mod sha256;
mod stats;
mod switcher;
mod top_bar;
mod trace;
mod tray;
mod volume;
mod window_cards;

use std::process::ExitCode;

use app::{DevOpts, Mode};
use windows::{
    core::w,
    Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS},
        System::Threading::CreateMutexW,
    },
};

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    /// Run the UI.
    Run(Mode, DevOpts),
    /// No arguments: start `dbb.exe` (which starts us as its child) and leave (3.5).
    Launch,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut args = args.into_iter();
    let mode = match args.next().as_deref() {
        None => return Ok(Command::Launch),
        Some("--standalone") => Mode::Standalone,
        Some("--guard") => {
            let value = args
                .next()
                .ok_or("--guard needs the guard's window handle")?;
            let hwnd = value
                .parse::<isize>()
                .map_err(|_| format!("--guard: {value:?} is not a window handle"))?;
            Mode::Guard(hwnd)
        }
        Some(other) => {
            return Err(format!(
                "unknown argument {other:?} (use --guard <hwnd> or --standalone)"
            ))
        }
    };
    // Development options, `--standalone` only: `--only-monitor primary|secondary|<device>`, `--run-secs <n>`,
    // `--simulate-removal <n>` (the glass device is removed once after n seconds: the recovery's live check),
    // `--sim-cursor <monitor>@<seconds>[,...]` (the dock's follow mode reads this script instead of the cursor),
    // `--show-label <index>` (every dock shows the name label of its item `index` without a hover),
    // `--open-popover calendar|about|volume|microphone|network|battery|tray|media|display|keyboard|bluetooth|stats` (that
    // popover opens under the first top bar once the bars are up). `--pin-popover` takes the same names, repeatable, in
    // `--guard` runs too: that popover
    // opens pinned and stays on screen (debugging).
    let mut dev = DevOpts::default();
    while let Some(arg) = args.next() {
        let known = [
            "--only-monitor",
            "--run-secs",
            "--simulate-removal",
            "--sim-cursor",
            "--show-label",
            "--open-popover",
        ];
        let pin = arg == "--pin-popover";
        if !pin && (mode != Mode::Standalone || !known.contains(&arg.as_str())) {
            return Err(format!("unexpected argument {arg:?}"));
        }
        let value = args.next().ok_or_else(|| format!("{arg} needs a value"))?;
        if pin {
            let kind = app::DevPopover::parse(&value)
                .ok_or_else(|| format!("--pin-popover: {value:?} is not calendar, about, volume, microphone, network, battery, tray, media, display, keyboard, bluetooth or stats"))?;
            if !dev.pin_popovers.contains(&kind) {
                dev.pin_popovers.push(kind);
            }
        } else if arg == "--only-monitor" {
            dev.only_monitor = Some(monitors::Only::parse(&value));
        } else if arg == "--show-label" {
            dev.show_label = Some(
                value
                    .parse::<usize>()
                    .map_err(|_| format!("--show-label: {value:?} is not an item index"))?,
            );
        } else if arg == "--open-popover" {
            dev.open_popover = Some(
                app::DevPopover::parse(&value)
                    .ok_or_else(|| format!("--open-popover: {value:?} is not calendar, about, volume, microphone, network, battery, tray, media, display, keyboard, bluetooth or stats"))?,
            );
        } else if arg == "--simulate-removal" {
            dev.simulate_removal = Some(value.parse::<u32>().ok().filter(|s| *s > 0).ok_or_else(
                || format!("--simulate-removal: {value:?} is not a number of seconds"),
            )?);
        } else if arg == "--sim-cursor" {
            dev.sim_cursor =
                dock::follow::parse_script(&value).map_err(|e| format!("--sim-cursor: {e}"))?;
        } else {
            let secs = value
                .parse::<u32>()
                .ok()
                .filter(|s| *s > 0)
                .ok_or_else(|| format!("--run-secs: {value:?} is not a number of seconds"))?;
            dev.run_secs = Some(secs);
        }
    }
    Ok(Command::Run(mode, dev))
}

/// `dbb.exe` next to this exe.
fn launch_guard() -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name("dbb.exe");
    std::process::Command::new(&exe)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("cannot start {}: {e}", exe.display()))
}

/// The UI mutex `Local\desktop-but-better.shell` (3.5); `None` when another UI runs.
fn single_instance() -> Option<windows::Win32::Foundation::HANDLE> {
    // SAFETY: a plain call with a literal name; `GetLastError` is read right after the call that sets it.
    unsafe {
        let h = CreateMutexW(None, false, w!("Local\\desktop-but-better.shell")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(h);
            return None;
        }
        Some(h)
    }
}

fn main() -> ExitCode {
    let command = match parse_args(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("dbb-shell: {e}");
            return ExitCode::from(2);
        }
    };
    logger::init();
    std::panic::set_hook(Box::new(|info| {
        log::error!("panic: {info}");
        logger::flush();
    }));
    let (mode, dev) = match command {
        Command::Launch => {
            let result = launch_guard();
            if let Err(e) = &result {
                log::error!("{e}");
            }
            logger::flush();
            return if result.is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
        Command::Run(mode, dev) => (mode, dev),
    };

    dbb_win::dpi::make_dpi_aware();
    // Before any worker: no thread holds the apartment for the whole run, and a cached activation factory dies with it.
    dbb_win::apartment::keep_mta_alive();
    let Some(_instance) = single_instance() else {
        log::warn!("another dbb-shell is running");
        logger::flush();
        // A guard that starts a second UI must see a failure, a user who double-clicked must not.
        return if matches!(mode, Mode::Guard(_)) {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        };
    };
    trace::init();
    log::info!("dbb-shell starts ({mode:?}, {dev:?})");
    // The GPU device takes about 0.3 s, mostly in the driver: it is made on a worker thread while the windows are created.
    glass_window::warm_up();
    let code = match app::run(mode, dev) {
        Ok(code) => code,
        Err(e) => {
            log::error!("{e}");
            1
        }
    };
    log::info!("dbb-shell exits with {code}");
    logger::flush();
    ExitCode::from(code as u8)
}

#[cfg(test)]
mod tests;
