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

#[test]
fn restore_with_a_running_guard_has_its_own_exit_code() {
    assert_eq!(restore_exit_code(RestoreOutcome::InstanceRunning), 3);
    assert_eq!(restore_exit_code(RestoreOutcome::RestoreInProgress), 4);
    for done in [
        RestoreOutcome::NothingToRestore,
        RestoreOutcome::ShownOnly { shown: 1 },
        RestoreOutcome::Restored {
            autohide: false,
            shown: 0,
        },
    ] {
        assert_eq!(restore_exit_code(done), 0);
    }
}

#[test]
fn only_a_plain_run_rotates_the_log() {
    assert!(is_guard(&p(&[])));
    assert!(is_guard(&p(&["--no-shell"])));
    for other in [
        &["--quit"][..],
        &["--restore"],
        &["--watchdog", "1"],
        &["--diag"],
    ] {
        assert!(!is_guard(&p(other)), "{other:?}");
    }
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
