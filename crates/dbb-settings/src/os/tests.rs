use super::*;

#[test]
fn the_other_exe_is_the_sibling_flavor_in_the_same_folder() {
    let classic = Path::new(r"C:\dbb\dbb-settings.exe");
    let glass = Path::new(r"C:\dbb\dbb-settings-glass.exe");
    assert_eq!(other_exe(classic, Flavor::Classic), glass);
    assert_eq!(other_exe(glass, Flavor::Glass), classic);
}

#[test]
fn exit_code_0_is_done_for_every_job() {
    for job in [
        DbbJob::Restore,
        DbbJob::Autostart(true),
        DbbJob::Autostart(false),
    ] {
        assert_eq!(outcome_of(job, Some(0)), DbbOutcome::Done);
    }
}

#[test]
fn restore_with_a_running_guard_has_its_own_outcome() {
    assert_eq!(
        outcome_of(DbbJob::Restore, Some(3)),
        DbbOutcome::InstanceRunning
    );
    // The same code from another job is just a failure.
    assert!(matches!(
        outcome_of(DbbJob::Autostart(true), Some(3)),
        DbbOutcome::Failed(_)
    ));
}

#[test]
fn restore_while_another_restore_runs_has_its_own_outcome() {
    assert_eq!(
        outcome_of(DbbJob::Restore, Some(4)),
        DbbOutcome::RestoreInProgress
    );
    assert!(matches!(
        outcome_of(DbbJob::Autostart(true), Some(4)),
        DbbOutcome::Failed(_)
    ));
}

#[test]
fn other_exit_codes_fail_with_a_sentence_that_names_the_command() {
    let DbbOutcome::Failed(text) = outcome_of(DbbJob::Autostart(true), Some(1)) else {
        panic!("expected a failure");
    };
    assert_eq!(text, "dbb --autostart on failed (exit code 1)");
    let DbbOutcome::Failed(text) = outcome_of(DbbJob::Restore, None) else {
        panic!("expected a failure");
    };
    assert_eq!(text, "dbb --restore failed (no exit code)");
}
