use std::fs;

use super::*;

#[test]
fn a_folder_the_user_made_in_temp_is_not_trusted() {
    // %TEMP% is the user's: the user owns what is made there and can rewrite its access list.
    let dir = std::env::temp_dir().join(format!("dbb-acl-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let why = check(&dir).expect_err("the user's own folder");
    assert!(
        why.contains("owned by") || why.contains("may change"),
        "{why}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_windows_folder_is_only_for_the_trusted_accounts() {
    // The system folder's entries are TrustedInstaller, SYSTEM, Administrators and read-only ones for the rest.
    let dir = crate::setup::system_dir().expect("the system folder");
    assert_eq!(check(&dir), Ok(()), "{}", dir.display());
}

#[test]
fn a_path_that_is_not_there_cannot_be_checked() {
    let why = check(Path::new(r"C:\no\such\folder")).unwrap_err();
    assert!(why.contains("could not be read"), "{why}");
}
