use super::*;

#[test]
fn the_task_runs_the_installed_copy_for_one_user_with_highest_privileges_and_no_trigger() {
    let xml = task_xml(
        "S-1-5-21-1-2-3-1001",
        r"C:\Program Files\desktop-but-better\dbb-admin-helper.exe",
    )
    .unwrap();
    for needle in [
        "<UserId>S-1-5-21-1-2-3-1001</UserId>",
        "<LogonType>InteractiveToken</LogonType>",
        "<RunLevel>HighestAvailable</RunLevel>",
        "<Triggers />",
        r"<Command>C:\Program Files\desktop-but-better\dbb-admin-helper.exe</Command>",
        "<Arguments>--serve</Arguments>",
        "<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>",
    ] {
        assert!(xml.contains(needle), "{needle}");
    }
    assert_eq!(
        xml.matches("Trigger").count(),
        1,
        "only the empty <Triggers /> element"
    );
    assert!(!xml.contains("<Password"), "no stored password");
}

#[test]
fn the_task_text_is_escaped_and_a_bad_sid_or_path_makes_none() {
    let xml = task_xml("S-1-5-18", r"C:\a&b<c>\h.exe").unwrap();
    assert!(xml.contains(r"C:\a&amp;b&lt;c&gt;\h.exe"));
    assert!(!xml.contains("a&b"));
    assert_eq!(task_xml("evil</UserId>", r"C:\h.exe"), None);
    assert_eq!(task_xml("S-1-5-18", ""), None);
    assert_eq!(task_xml("S-1-5-18", "C:\\h.exe\n<Exec>"), None);
}

#[test]
fn the_install_folder_is_under_program_files_and_the_exe_is_in_it() {
    let dir = install_dir().expect("the Program Files folder");
    assert!(dir.ends_with(names::INSTALL_DIR));
    assert_eq!(installed_exe().unwrap(), dir.join(names::HELPER_EXE));
    assert_eq!(
        registration_path().unwrap(),
        dir.join(names::REGISTRATION_FILE)
    );
}

#[test]
fn a_missing_installed_copy_reads_as_off() {
    // No registration is written by any test, so on a machine without the helper the state is off, whatever the shipped file.
    if read_registration().is_none() {
        assert_eq!(
            status(Path::new(r"C:\no\such\dbb-admin-helper.exe")),
            Status::Off
        );
    }
}

#[test]
fn files_are_compared_by_size_first_then_by_bytes() {
    let dir = std::env::temp_dir().join(format!("dbb-same-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    };
    let (a, same, longer, other) = (
        write("a", b"abcd"),
        write("same", b"abcd"),
        write("longer", b"abcde"),
        write("other", b"abce"),
    );
    assert_eq!(same_file_contents(&a, &same), Some(true));
    assert_eq!(same_file_contents(&a, &longer), Some(false));
    assert_eq!(
        same_file_contents(&a, &other),
        Some(false),
        "same size, other bytes"
    );
    assert_eq!(same_file_contents(&a, &dir.join("missing")), None);
    let _ = std::fs::remove_dir_all(&dir);
}
