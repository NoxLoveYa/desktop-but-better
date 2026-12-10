use super::*;

fn prepared(line: &str, admin: bool, existing: &[&str]) -> Option<Line> {
    prepare_with(
        line,
        admin,
        Some(r"C:\Users\me".into()),
        |s| s.replace("%appdata%", r"C:\Users\me\AppData\Roaming"),
        |p| existing.contains(&p),
    )
}

fn error(code: u32) -> RunError {
    RunError {
        code,
        file: "nosuch".into(),
    }
}

#[test]
fn a_line_runs_in_the_profile_folder_with_its_environment_expanded() {
    let l = prepared("notepad x.txt", false, &[]).unwrap();
    assert_eq!(l.file, "notepad");
    assert_eq!(l.args.as_deref(), Some("x.txt"));
    assert_eq!(l.dir.as_deref(), Some(r"C:\Users\me"));
    assert!(!l.elevated && !l.hidden);
    let l = prepared("%appdata%", false, &[r"C:\Users\me\AppData\Roaming"]).unwrap();
    assert_eq!(l.file, r"C:\Users\me\AppData\Roaming");
    assert_eq!(l.args, None, "an existing path is the whole line");
}

#[test]
fn admin_runs_with_the_runas_verb_and_an_empty_line_runs_nothing() {
    assert!(prepared("cmd", true, &[]).unwrap().elevated);
    assert_eq!(prepared("   ", false, &[]), None);
}

#[test]
fn each_failure_has_its_note_and_a_declined_prompt_has_none() {
    let note = |code| failure_note(&error(code));
    assert_eq!(note(2).as_deref(), Some("Windows cannot find 'nosuch'."));
    assert_eq!(note(3).as_deref(), Some("Windows cannot find 'nosuch'."));
    assert_eq!(
        note(1155).as_deref(),
        Some("No app is set to open 'nosuch'.")
    );
    assert_eq!(
        note(5).as_deref(),
        Some("Access denied. Try Ctrl+Shift+Enter to run it as administrator.")
    );
    assert_eq!(note(87).as_deref(), Some("Could not run it (error 87)."));
    assert_eq!(note(1223), None);
}

#[test]
fn taskkill_names_every_pid_and_takes_its_folder_from_the_caller() {
    let procs = [
        ProcRef {
            pid: 10,
            created: 1,
        },
        ProcRef {
            pid: 20,
            created: 2,
        },
    ];
    let l = taskkill(r"C:\Windows\System32", &procs).unwrap();
    assert_eq!(l.file, r"C:\Windows\System32\taskkill.exe");
    assert_eq!(l.args.as_deref(), Some("/F /PID 10 /PID 20"));
    assert!(l.elevated && l.hidden);
    assert_eq!(taskkill(r"C:\Windows\System32", &[]), None);
}
