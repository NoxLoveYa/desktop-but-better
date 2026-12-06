//! `dbb.exe`: argument dispatch (docs/taskbar-hide-restore.md section 10) and the panic hook (6.5). Single instance, the
//! build floor, the control handler, the watchdog and end-session handling live in `dbb-taskbar`.
//!
//! Release builds have no console window; debug builds keep it for logs and Ctrl+C.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod diag;
mod logger;
mod watchdog;

#[cfg(debug_assertions)]
use dbb_taskbar::DebugFault;
use dbb_taskbar::{Config, Error, RestoreOutcome};
use std::process::ExitCode;

const USAGE: &str = "usage: dbb [--no-shell | --quit | --restore | --diag | --autostart on|off]";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    /// Hide the taskbar and supervise `dbb-shell.exe`; `no_shell`: phase 1 only (docs/shell-design.md 3.5).
    Run {
        no_shell: bool,
    },
    Autostart(bool),
    Quit,
    Restore,
    Diag,
    Watchdog(String),
    #[cfg(debug_assertions)]
    DebugPanic,
    #[cfg(debug_assertions)]
    DebugCrash,
    Help,
    Usage(String),
}

fn parse(args: &[String]) -> Command {
    let mut it = args.iter().map(String::as_str);
    let Some(first) = it.next() else {
        return Command::Run { no_shell: false };
    };
    let rest: Vec<&str> = it.collect();
    match (first, rest.as_slice()) {
        ("--no-shell", []) => Command::Run { no_shell: true },
        ("--autostart", [v]) => match dbb_taskbar::autostart::parse_switch(v) {
            Some(on) => Command::Autostart(on),
            None => Command::Usage("--autostart takes on or off".to_owned()),
        },
        ("--autostart", _) => Command::Usage("--autostart takes on or off".to_owned()),
        ("--quit", []) => Command::Quit,
        ("--restore", []) => Command::Restore,
        ("--diag", []) => Command::Diag,
        ("--watchdog", [h]) => Command::Watchdog((*h).to_owned()),
        ("--watchdog", _) => Command::Usage("--watchdog takes one handle".to_owned()),
        #[cfg(debug_assertions)]
        ("--debug-panic", []) => Command::DebugPanic,
        #[cfg(debug_assertions)]
        ("--debug-crash", []) => Command::DebugCrash,
        ("--help" | "-h", []) => Command::Help,
        (other, _) => Command::Usage(format!("unknown or malformed argument: {other}")),
    }
}

/// Exit code of `dbb --restore` when a guard runs: it owns the state, nothing was touched (the settings window shows
/// "dbb is running; quit it first" for it; the number is repeated in `dbb-settings/src/os.rs`).
const EXIT_INSTANCE_RUNNING: u8 = 3;

/// Exit code of `dbb --restore` when another restore holds the instance: try again in a moment (the settings window
/// shows "a restore is in progress"; the number is repeated in `dbb-settings/src/os.rs`).
const EXIT_RESTORE_IN_PROGRESS: u8 = 4;

/// Runs the command and returns its exit code (0 unless the command says more than "worked").
fn dispatch(cmd: Command) -> Result<u8, Error> {
    match cmd {
        Command::Run { no_shell } => dbb_taskbar::run_on_current_thread(Config {
            no_shell,
            ..Config::default()
        })
        .map(|()| 0),
        Command::Autostart(on) => dbb_taskbar::set_autostart(on).map(|()| {
            log::info!("autostart {}", if on { "on" } else { "off" });
            // Release builds have no console of their own: print into the one that started us.
            dbb_taskbar::os::attach_parent_console();
            println!("autostart: {}", if on { "on" } else { "off" });
            0
        }),
        Command::Quit => dbb_taskbar::request_quit().map(|()| {
            log::info!("quit requested");
            0
        }),
        Command::Restore => {
            // Release builds have no console of their own: print into the one that started us.
            dbb_taskbar::os::attach_parent_console();
            dbb_taskbar::restore_from_state_file().map(|outcome| {
                log::info!("restore: {outcome:?}");
                println!("restore: {outcome:?}");
                restore_exit_code(outcome)
            })
        }
        Command::Diag => diag::run().map(|()| 0),
        Command::Watchdog(handle) => watchdog::run(&handle).map(|()| 0),
        #[cfg(debug_assertions)]
        Command::DebugPanic => dbb_taskbar::run_on_current_thread(Config {
            debug_fault: Some(DebugFault::Panic),
            ..Config::default()
        })
        .map(|()| 0),
        #[cfg(debug_assertions)]
        Command::DebugCrash => dbb_taskbar::run_on_current_thread(Config {
            debug_fault: Some(DebugFault::Crash),
            ..Config::default()
        })
        .map(|()| 0),
        Command::Help | Command::Usage(_) => unreachable!("handled in main"),
    }
}

fn restore_exit_code(outcome: RestoreOutcome) -> u8 {
    match outcome {
        RestoreOutcome::InstanceRunning => EXIT_INSTANCE_RUNNING,
        RestoreOutcome::RestoreInProgress => EXIT_RESTORE_IN_PROGRESS,
        _ => 0,
    }
}

/// Only the guard (a plain run) rotates `dbb.log`.
fn is_guard(cmd: &Command) -> bool {
    match cmd {
        Command::Run { .. } => true,
        #[cfg(debug_assertions)]
        Command::DebugPanic | Command::DebugCrash => true,
        _ => false,
    }
}

/// 6.5: log and flush first, then restore in-process when the watchdog is not alive. In release builds
/// (`panic = "abort"`) the process ends right after the hook; the watchdog then restores.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        log::error!("panic: {info}");
        logger::flush();
        dbb_taskbar::restore_on_panic();
        logger::flush();
    }));
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = parse(&args);
    match &cmd {
        Command::Help => {
            // Release builds have no console of their own: print into the one that started us.
            dbb_taskbar::os::attach_parent_console();
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Command::Usage(msg) => {
            dbb_taskbar::os::attach_parent_console();
            eprintln!("{msg}\n{USAGE}");
            return ExitCode::from(1);
        }
        _ => {}
    }
    logger::init(is_guard(&cmd));
    install_panic_hook();
    log::info!("dbb {} start: {cmd:?}", env!("CARGO_PKG_VERSION"));
    let result = dispatch(cmd);
    let code = match result {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            log::error!("{e}");
            // Release builds have no console of their own: print into the one that started us.
            dbb_taskbar::os::attach_parent_console();
            eprintln!("dbb: {e}");
            ExitCode::from(e.exit_code())
        }
    };
    logger::flush();
    code
}

#[cfg(test)]
mod tests;
