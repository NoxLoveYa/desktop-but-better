use std::{fs, path::PathBuf};

use super::*;

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dbb-fsid-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_text_comparison_ignores_case_separators_prefix_and_a_trailing_slash() {
    for other in [
        r"c:\apps\DBB\dbb-shell.EXE",
        r"\\?\C:\Apps\dbb\dbb-shell.exe",
        "C:/Apps/dbb/dbb-shell.exe",
        r"C:\Apps\dbb\dbb-shell.exe\",
    ] {
        assert!(
            same_path_text(r"C:\Apps\dbb\dbb-shell.exe", other),
            "{other}"
        );
    }
    assert!(!same_path_text(
        r"C:\Apps\dbb\dbb-shell.exe",
        r"C:\Apps\dbb\other.exe"
    ));
    assert!(!same_path_text("", ""));
}

#[test]
fn a_renamed_file_and_a_hard_link_are_the_same_file_and_a_copy_is_not() {
    let dir = scratch("same");
    let a = dir.join("a.exe");
    fs::write(&a, b"one").unwrap();
    let id = id_of_path(a.to_str().unwrap()).expect("identity");
    let renamed = dir.join("b.exe");
    fs::rename(&a, &renamed).unwrap();
    assert_eq!(id_of_path(renamed.to_str().unwrap()), Some(id));
    let link = dir.join("link.exe");
    fs::hard_link(&renamed, &link).unwrap();
    assert!(same_image(
        renamed.to_str().unwrap(),
        link.to_str().unwrap()
    ));
    let copy = dir.join("copy.exe");
    fs::copy(&renamed, &copy).unwrap();
    assert!(!same_image(
        renamed.to_str().unwrap(),
        copy.to_str().unwrap()
    ));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_identity_ignores_how_the_path_is_spelled() {
    let dir = scratch("spell");
    let f = dir.join("File.exe");
    fs::write(&f, b"x").unwrap();
    let upper = f.to_str().unwrap().to_uppercase();
    assert!(same_image(f.to_str().unwrap(), &upper));
    assert_eq!(
        id_of_path(f.to_str().unwrap()),
        id_of_path(&format!(r"\\?\{}", f.to_str().unwrap()))
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_file_that_cannot_be_opened_falls_back_to_the_text() {
    let (a, b) = (r"C:\no\such\Dir\x.exe", r"c:\NO\such\dir\X.EXE");
    assert_eq!(id_of_path(a), None);
    assert!(same_image(a, b));
    assert!(!same_image(a, r"C:\no\such\Dir\y.exe"));
}
