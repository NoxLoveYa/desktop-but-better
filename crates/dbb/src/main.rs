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
use dbb_taskbar::{Config, Error};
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

fn dispatch(cmd: Command) -> Result<(), Error> {
    match cmd {
        Command::Run { no_shell } => dbb_taskbar::run_on_current_thread(Config {
            no_shell,
            ..Config::default()
        }),
        Command::Autostart(on) => dbb_taskbar::set_autostart(on).map(|()| {
            log::info!("autostart {}", if on { "on" } else { "off" });
            // Release builds have no console of their own: print into the one that started us.
            dbb_taskbar::os::attach_parent_console();
            println!("autostart: {}", if on { "on" } else { "off" });
        }),
        Command::Quit => dbb_taskbar::request_quit().map(|()| log::info!("quit requested")),
        Command::Restore => {
            // Release builds have no console of their own: print into the one that started us.
            dbb_taskbar::os::attach_parent_console();
            dbb_taskbar::restore_from_state_file().map(|outcome| {
                log::info!("restore: {outcome:?}");
                println!("restore: {outcome:?}");
            })
        }
        Command::Diag => diag::run(),
        Command::Watchdog(handle) => watchdog::run(&handle),
        #[cfg(debug_assertions)]
        Command::DebugPanic => dbb_taskbar::run_on_current_thread(Config {
            debug_fault: Some(DebugFault::Panic),
            ..Config::default()
        }),
        #[cfg(debug_assertions)]
        Command::DebugCrash => dbb_taskbar::run_on_current_thread(Config {
            debug_fault: Some(DebugFault::Crash),
            ..Config::default()
        }),
        Command::Help | Command::Usage(_) => unreachable!("handled in main"),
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
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Command::Usage(msg) => {
            eprintln!("{msg}\n{USAGE}");
            return ExitCode::from(1);
        }
        _ => {}
    }
    logger::init();
    install_panic_hook();
    log::info!("dbb {} start: {cmd:?}", env!("CARGO_PKG_VERSION"));
    let result = dispatch(cmd);
    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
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
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Command {
        parse(&args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn no_args_runs() {
        assert_eq!(p(&[]), Command::Run { no_shell: false });
    }

    #[test]
    fn no_shell_and_autostart() {
        assert_eq!(p(&["--no-shell"]), Command::Run { no_shell: true });
        assert_eq!(p(&["--autostart", "on"]), Command::Autostart(true));
        assert_eq!(p(&["--autostart", "off"]), Command::Autostart(false));
        assert!(matches!(p(&["--autostart"]), Command::Usage(_)));
        assert!(matches!(p(&["--autostart", "maybe"]), Command::Usage(_)));
        assert!(matches!(
            p(&["--autostart", "on", "off"]),
            Command::Usage(_)
        ));
        assert!(matches!(p(&["--no-shell", "--quit"]), Command::Usage(_)));
    }

    #[test]
    fn every_command_of_section_10() {
        assert_eq!(p(&["--quit"]), Command::Quit);
        assert_eq!(p(&["--restore"]), Command::Restore);
        assert_eq!(p(&["--diag"]), Command::Diag);
        assert_eq!(
            p(&["--watchdog", "123"]),
            Command::Watchdog("123".to_owned())
        );
        assert_eq!(p(&["--help"]), Command::Help);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn debug_fault_flags() {
        assert_eq!(p(&["--debug-panic"]), Command::DebugPanic);
        assert_eq!(p(&["--debug-crash"]), Command::DebugCrash);
    }

    #[test]
    fn bad_input_is_usage() {
        assert!(matches!(p(&["--watchdog"]), Command::Usage(_)));
        assert!(matches!(p(&["--quit", "x"]), Command::Usage(_)));
        assert!(matches!(p(&["--nope"]), Command::Usage(_)));
    }
}
