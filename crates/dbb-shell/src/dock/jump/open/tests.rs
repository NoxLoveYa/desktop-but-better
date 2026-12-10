use super::*;

#[test]
fn the_owner_is_the_handler_with_the_same_path() {
    assert!(is_owner(r"C:\Apps\Edit\edit.exe", r"c:\apps\edit\EDIT.EXE"));
    assert!(is_owner(r"C:/Apps/Edit/edit.exe", r"C:\Apps\Edit\edit.exe"));
    assert!(is_owner(r#""C:\Apps\edit.exe""#, r"C:\Apps\edit.exe"));
}

#[test]
fn a_handler_named_by_file_only_matches_by_file_name() {
    assert!(is_owner("notepad.exe", r"C:\Windows\System32\notepad.exe"));
    assert!(is_owner(r"C:\Windows\notepad.exe", "NOTEPAD.EXE"));
}

#[test]
fn another_exe_or_folder_is_not_the_owner() {
    assert!(!is_owner(r"C:\Apps\a\edit.exe", r"C:\Apps\b\edit.exe"));
    assert!(!is_owner(r"C:\Apps\edit.exe", r"C:\Apps\other.exe"));
    assert!(!is_owner("", r"C:\Apps\edit.exe"));
    assert!(!is_owner(r"C:\Apps\edit.exe", ""));
}

#[test]
fn a_task_with_nothing_to_start_starts_nothing() {
    let spec = OpenSpec::Task {
        target: None,
        args: None,
        dir: None,
        aumid: None,
    };
    assert!(!open(&spec, None));
}
