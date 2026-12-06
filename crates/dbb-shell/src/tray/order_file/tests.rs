use super::*;
use dbb_win::tray::order::Identity;

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dbb-trayorder-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn id(uid: u32) -> Identity {
    Identity::Exe {
        path: "c:\\app.exe".into(),
        uid,
    }
}

#[test]
fn a_missing_file_and_a_broken_one_give_an_empty_list() {
    let d = dir("broken");
    assert!(load_from(&d.join(FILE_NAME)).is_empty(), "missing");
    std::fs::create_dir_all(&d).unwrap();
    for text in ["", "{", "[1, 2]", "{\"icons\": \"no\"}"] {
        std::fs::write(d.join(FILE_NAME), text).unwrap();
        assert!(load_from(&d.join(FILE_NAME)).is_empty(), "{text:?}");
    }
    // A path that cannot be read as a file (a folder) is no failure either.
    assert!(load_from(&d).is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_file_past_the_size_bound_is_not_read() {
    let d = dir("big");
    std::fs::create_dir_all(&d).unwrap();
    let path = d.join(FILE_NAME);
    let one = r#"{"icons": [{"exe": "c:\\a.exe", "uid": 1}], "pad": ""#;
    let pad = "x".repeat(MAX_FILE_BYTES as usize);
    std::fs::write(&path, format!("{one}{pad}\"}}")).unwrap();
    assert!(load_from(&path).is_empty(), "valid JSON, but too large");
    std::fs::write(&path, format!("{one}\"}}")).unwrap();
    assert_eq!(load_from(&path).len(), 1, "the same list, small");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn what_is_saved_is_loaded_in_the_same_order_and_leaves_no_temp_file() {
    let d = dir("roundtrip");
    let path = d.join(FILE_NAME);
    let mut book = OrderBook::default();
    for uid in [3, 1, 2] {
        book.note(id(uid));
    }
    let text = book.take_dirty().unwrap();
    assert!(save_to(&path, &text));
    let back = load_from(&path);
    assert_eq!(
        [3, 1, 2].map(|u| back.rank(&id(u))),
        [Some(0), Some(1), Some(2)]
    );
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
    assert!(load().is_empty());
}
