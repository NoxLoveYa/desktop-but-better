use super::*;
use dbb_win::tray::saved::Picture;

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dbb-trayicons-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn icon(uid: u32) -> SavedIcon {
    SavedIcon {
        hwnd: 0x40,
        uid,
        pid: 100,
        exe: "c:\\app.exe".into(),
        guid: None,
        callback_msg: 0x401,
        version: 4,
        state: 0,
        show_tip: false,
        tip: "tip".into(),
        picture: Picture::fit(1, 1, &[1, 2, 3, 4]),
    }
}

#[test]
fn a_missing_file_is_an_empty_list_and_a_broken_one_is_an_error_that_the_loader_warns_about() {
    let d = dir("broken");
    let path = d.join(FILE_NAME);
    assert_eq!(read(&path), Ok(SavedSet::default()), "missing: no warning");
    std::fs::create_dir_all(&d).unwrap();
    for text in ["", "{", "[1, 2]", "{\"icons\": \"no\"}"] {
        std::fs::write(&path, text).unwrap();
        assert!(read(&path).is_err(), "{text:?}: the loader warns once");
        assert_eq!(load_from(&path), SavedSet::default(), "{text:?}");
    }
    // A path that cannot be read as a file (a folder) is an error too, and no restore either.
    assert!(read(&d).is_err());
    assert_eq!(load_from(&d), SavedSet::default());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_file_past_the_size_bound_is_an_error_before_it_is_read() {
    let d = dir("big");
    std::fs::create_dir_all(&d).unwrap();
    let path = d.join(FILE_NAME);
    std::fs::write(
        &path,
        format!(
            "{{\"icons\": [], \"pad\": \"{}\"}}",
            "x".repeat(MAX_FILE_BYTES as usize)
        ),
    )
    .unwrap();
    let err = read(&path).unwrap_err();
    assert!(err.contains("too large"), "{err}");
    assert_eq!(load_from(&path), SavedSet::default());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn what_is_saved_is_loaded_the_same_and_leaves_no_temp_file() {
    let d = dir("roundtrip");
    let path = d.join(FILE_NAME);
    let set = SavedSet {
        icons: vec![icon(3), icon(1)],
    };
    assert!(save_to(&path, &set.to_json()));
    assert_eq!(load_from(&path), set);
    let files: Vec<_> = std::fs::read_dir(&d)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(files, [FILE_NAME]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn tests_never_use_the_real_file() {
    assert!(path().is_none());
    assert!(!save("{}"));
    assert_eq!(load(), SavedSet::default());
}
