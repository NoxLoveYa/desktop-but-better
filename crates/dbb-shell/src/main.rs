//! `dbb-shell.exe`: the UI process of desktop-but-better (docs/shell-design.md 3 and 4): a top bar on every monitor
//! and one dock, as app bars. Started by the guard as `dbb-shell.exe --guard <hwnd>`, or by a developer as
//! `--standalone` (no guard, the Windows taskbar stays). W4a is the skeleton: windows, placement, reservation,
//! monitors, fullscreen, settings watch and the guard link; the glass and the content come in later packages.
// Release builds open no console window (the log goes to its file).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod anim;
mod app;
mod appbar;
mod apps;
mod backdrop_timer;
mod bar;
mod battery;
mod clock;
mod dock;
mod fullscreen;
mod glass_window;
mod guard;
mod logger;
mod memtrace;
mod menu;
mod menus;
mod monitors;
mod msgs;
mod network;
mod popover;
mod popup;
mod reentry;
mod refraction_triggers;
mod settings_watch;
mod top_bar;
mod trace;
mod tray;
mod volume;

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
    // `--sim-cursor <monitor>@<seconds>[,...]` (the dock's follow mode reads this script instead of the cursor),
    // `--show-label <index>` (every dock shows the name label of its item `index` without a hover),
    // `--open-popover calendar|about|volume|network|battery|tray` (that popover opens under the first top bar once the bars
    // are up). `--pin-popover calendar|about|volume|network|battery|tray`, repeatable, in `--guard` runs too: that popover
    // opens pinned and stays on screen (debugging).
    let mut dev = DevOpts::default();
    while let Some(arg) = args.next() {
        let known = [
            "--only-monitor",
            "--run-secs",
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
                .ok_or_else(|| format!("--pin-popover: {value:?} is not calendar, about, volume, network, battery or tray"))?;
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
                    .ok_or_else(|| format!("--open-popover: {value:?} is not calendar, about, volume, network, battery or tray"))?,
            );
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
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Command, String> {
        parse_args(list.iter().map(|s| s.to_string()))
    }

    #[test]
    fn no_arguments_launch_the_guard() {
        assert_eq!(args(&[]), Ok(Command::Launch));
    }

    #[test]
    fn the_two_modes() {
        assert_eq!(
            args(&["--standalone"]),
            Ok(Command::Run(Mode::Standalone, DevOpts::default()))
        );
        assert_eq!(
            args(&["--guard", "263720"]),
            Ok(Command::Run(Mode::Guard(263720), DevOpts::default()))
        );
    }

    #[test]
    fn standalone_takes_the_development_options() {
        let dev = DevOpts {
            only_monitor: Some(monitors::Only::Secondary),
            run_secs: Some(20),
            ..DevOpts::default()
        };
        assert_eq!(
            args(&[
                "--standalone",
                "--only-monitor",
                "secondary",
                "--run-secs",
                "20"
            ]),
            Ok(Command::Run(Mode::Standalone, dev))
        );
        let dev = DevOpts {
            only_monitor: Some(monitors::Only::Device("DISPLAY2".into())),
            ..DevOpts::default()
        };
        assert_eq!(
            args(&["--standalone", "--only-monitor", "DISPLAY2"]),
            Ok(Command::Run(Mode::Standalone, dev))
        );
        let dev = DevOpts {
            sim_cursor: vec![(2, monitors::Only::Secondary), (8, monitors::Only::Primary)],
            ..DevOpts::default()
        };
        assert_eq!(
            args(&["--standalone", "--sim-cursor", "secondary@2,primary@8"]),
            Ok(Command::Run(Mode::Standalone, dev))
        );
        assert!(args(&["--standalone", "--sim-cursor", "secondary"]).is_err());
        assert!(args(&["--guard", "1", "--sim-cursor", "primary@1"]).is_err());
        let dev = DevOpts {
            show_label: Some(2),
            ..DevOpts::default()
        };
        assert_eq!(
            args(&["--standalone", "--show-label", "2"]),
            Ok(Command::Run(Mode::Standalone, dev))
        );
        assert!(args(&["--standalone", "--show-label", "x"]).is_err());
        let dev = DevOpts {
            open_popover: Some(app::DevPopover::About),
            ..DevOpts::default()
        };
        assert_eq!(
            args(&["--standalone", "--open-popover", "about"]),
            Ok(Command::Run(Mode::Standalone, dev))
        );
        let dev = DevOpts {
            open_popover: Some(app::DevPopover::Volume),
            ..DevOpts::default()
        };
        assert_eq!(
            args(&["--standalone", "--open-popover", "volume"]),
            Ok(Command::Run(Mode::Standalone, dev))
        );
        let dev = DevOpts {
            open_popover: Some(app::DevPopover::Network),
            ..DevOpts::default()
        };
        assert_eq!(
            args(&["--standalone", "--open-popover", "network"]),
            Ok(Command::Run(Mode::Standalone, dev))
        );
        let dev = DevOpts {
            open_popover: Some(app::DevPopover::Battery),
            ..DevOpts::default()
        };
        assert_eq!(
            args(&["--standalone", "--open-popover", "battery"]),
            Ok(Command::Run(Mode::Standalone, dev))
        );
        assert!(args(&["--standalone", "--open-popover", "menu"]).is_err());
        assert!(args(&["--guard", "1", "--open-popover", "about"]).is_err());
        assert!(args(&["--standalone", "--only-monitor"]).is_err());
        assert!(args(&["--standalone", "--run-secs", "0"]).is_err());
        assert!(args(&["--standalone", "--run-secs", "x"]).is_err());
        assert!(args(&["--guard", "1", "--only-monitor", "primary"]).is_err());
    }

    #[test]
    fn pin_popover_is_repeatable_and_works_standalone_and_under_the_guard() {
        use app::DevPopover::{Battery, Calendar, Volume};
        let dev = DevOpts {
            pin_popovers: vec![Calendar, Volume],
            ..DevOpts::default()
        };
        assert_eq!(
            args(&[
                "--standalone",
                "--pin-popover",
                "calendar",
                "--pin-popover",
                "volume"
            ]),
            Ok(Command::Run(Mode::Standalone, dev.clone()))
        );
        assert_eq!(
            args(&[
                "--guard",
                "7",
                "--pin-popover",
                "calendar",
                "--pin-popover",
                "volume"
            ]),
            Ok(Command::Run(Mode::Guard(7), dev))
        );
        // A repeat is one pin; all five widgets are known; the other development options mix in (standalone only).
        let dev = DevOpts {
            pin_popovers: vec![Battery],
            ..DevOpts::default()
        };
        assert_eq!(
            args(&[
                "--standalone",
                "--pin-popover",
                "battery",
                "--pin-popover",
                "battery"
            ]),
            Ok(Command::Run(Mode::Standalone, dev))
        );
        for name in ["calendar", "volume", "network", "battery", "about", "tray"] {
            assert!(
                args(&["--standalone", "--pin-popover", name]).is_ok(),
                "{name}"
            );
        }
        let dev = DevOpts {
            pin_popovers: vec![Calendar],
            run_secs: Some(20),
            ..DevOpts::default()
        };
        assert_eq!(
            args(&[
                "--standalone",
                "--pin-popover",
                "calendar",
                "--run-secs",
                "20"
            ]),
            Ok(Command::Run(Mode::Standalone, dev))
        );
        assert!(args(&[
            "--guard",
            "7",
            "--pin-popover",
            "calendar",
            "--run-secs",
            "20"
        ])
        .is_err());
        assert!(args(&["--standalone", "--pin-popover", "menu"]).is_err());
        assert!(args(&["--standalone", "--pin-popover"]).is_err());
    }

    #[test]
    fn bad_command_lines_are_errors() {
        assert!(args(&["--guard"]).is_err());
        assert!(args(&["--guard", "abc"]).is_err());
        assert!(args(&["--standalone", "--guard", "1"]).is_err());
        assert!(args(&["--nope"]).is_err());
    }
}
