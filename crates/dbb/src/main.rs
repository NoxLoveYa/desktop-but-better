//! `dbb.exe`: argument dispatch (docs/taskbar-hide-restore.md section 10). Single instance, panic hook and the
//! control handler arrive in build step 7; every command below is a stub until its step.
//!
//! Release builds have no console window; debug builds keep it for logs and Ctrl+C.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod diag;
mod logger;
mod watchdog;

use dbb_taskbar::{Config, Error};
use std::process::ExitCode;

const USAGE: &str = "usage: dbb [--quit | --restore | --diag]";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Run,
    Quit,
    Restore,
    Diag,
    Watchdog(String),
    #[cfg(debug_assertions)]
    DebugPanic,
    #[cfg(debug_assertions)]
    DebugCrash,
    /// TEMPORARY (build step 5, removed with step 6): write the state file, sweep once, exit with the taskbar hidden.
    #[cfg(debug_assertions)]
    DevSweepOnce,
    Help,
    Usage(String),
}

fn parse(args: &[String]) -> Command {
    let mut it = args.iter().map(String::as_str);
    let Some(first) = it.next() else { return Command::Run };
    let rest: Vec<&str> = it.collect();
    match (first, rest.as_slice()) {
        ("--quit", []) => Command::Quit,
        ("--restore", []) => Command::Restore,
        ("--diag", []) => Command::Diag,
        ("--watchdog", [h]) => Command::Watchdog((*h).to_owned()),
        ("--watchdog", _) => Command::Usage("--watchdog takes one handle".to_owned()),
        #[cfg(debug_assertions)]
        ("--debug-panic", []) => Command::DebugPanic,
        #[cfg(debug_assertions)]
        ("--debug-crash", []) => Command::DebugCrash,
        #[cfg(debug_assertions)]
        ("--dev-sweep-once", []) => Command::DevSweepOnce,
        ("--help" | "-h", []) => Command::Help,
        (other, _) => Command::Usage(format!("unknown or malformed argument: {other}")),
    }
}

fn dispatch(cmd: Command) -> Result<(), Error> {
    match cmd {
        Command::Run => dbb_taskbar::run_on_current_thread(Config::default()),
        Command::Quit => Err(Error::NotImplemented("--quit (build step 7)")),
        Command::Restore => {
            // Release builds have no console of their own: print into the one that started us.
            dbb_taskbar::os::attach_parent_console();
            dbb_taskbar::restore_from_state_file().map(|outcome| {
                log::info!("restore: {outcome:?}");
                println!("restore: {outcome:?}");
            })
        }
        #[cfg(debug_assertions)]
        Command::DevSweepOnce => {
            dbb_taskbar::os::attach_parent_console();
            dbb_taskbar::dev_sweep_once().map(|lines| {
                for l in lines {
                    log::info!("dev-sweep-once: {l}");
                    println!("{l}");
                }
                println!("taskbar left hidden. Put it back with: dbb --restore");
            })
        }
        Command::Diag => diag::run(),
        Command::Watchdog(handle) => watchdog::run(&handle),
        #[cfg(debug_assertions)]
        Command::DebugPanic => Err(Error::NotImplemented("--debug-panic (build step 7)")),
        #[cfg(debug_assertions)]
        Command::DebugCrash => Err(Error::NotImplemented("--debug-crash (build step 7)")),
        Command::Help | Command::Usage(_) => unreachable!("handled in main"),
    }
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
    log::info!("dbb {} start: {cmd:?}", env!("CARGO_PKG_VERSION"));
    let result = dispatch(cmd);
    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log::error!("{e}");
            eprintln!("dbb: {e}");
            ExitCode::from(1)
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
        assert_eq!(p(&[]), Command::Run);
    }

    #[test]
    fn every_command_of_section_10() {
        assert_eq!(p(&["--quit"]), Command::Quit);
        assert_eq!(p(&["--restore"]), Command::Restore);
        assert_eq!(p(&["--diag"]), Command::Diag);
        assert_eq!(p(&["--watchdog", "123"]), Command::Watchdog("123".to_owned()));
        assert_eq!(p(&["--help"]), Command::Help);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn debug_fault_flags() {
        assert_eq!(p(&["--debug-panic"]), Command::DebugPanic);
        assert_eq!(p(&["--debug-crash"]), Command::DebugCrash);
        assert_eq!(p(&["--dev-sweep-once"]), Command::DevSweepOnce);
    }

    #[test]
    fn bad_input_is_usage() {
        assert!(matches!(p(&["--watchdog"]), Command::Usage(_)));
        assert!(matches!(p(&["--quit", "x"]), Command::Usage(_)));
        assert!(matches!(p(&["--nope"]), Command::Usage(_)));
    }
}
