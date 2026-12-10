use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, UNIX_EPOCH};

use super::*;

const HIDDEN: u32 = 0x2;
const SYSTEM: u32 = 0x4;
const DIRECTORY: u32 = 0x10;

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn entry(name: &str, created: u64, modified: u64, attrs: u32) -> Entry {
    Entry {
        name: name.into(),
        path: PathBuf::from("C:\\dir").join(name),
        created: at(created),
        modified: at(modified),
        attrs,
        is_dir: attrs & DIRECTORY != 0,
    }
}

fn names(list: &[Entry]) -> Vec<&str> {
    list.iter().map(|e| e.name.as_str()).collect()
}

#[test]
fn added_sorts_by_creation_newest_first() {
    let list = vec![
        entry("a", 10, 99, 0),
        entry("b", 30, 1, 0),
        entry("c", 20, 50, 0),
    ];
    assert_eq!(names(&pick_newest(list, 10, Sort::Added)), ["b", "c", "a"]);
}

#[test]
fn modified_sorts_by_write_time_newest_first() {
    let list = vec![
        entry("a", 10, 99, 0),
        entry("b", 30, 1, 0),
        entry("c", 20, 50, 0),
    ];
    assert_eq!(
        names(&pick_newest(list, 10, Sort::Modified)),
        ["a", "c", "b"]
    );
}

#[test]
fn name_sorts_case_insensitively_a_first() {
    let list = vec![
        entry("beta", 1, 1, 0),
        entry("Alpha", 2, 2, 0),
        entry("charlie", 3, 3, 0),
    ];
    assert_eq!(
        names(&pick_newest(list, 10, Sort::Name)),
        ["Alpha", "beta", "charlie"]
    );
}

#[test]
fn ties_break_by_name_then_exact_name() {
    let list = vec![
        entry("b", 5, 5, 0),
        entry("A", 5, 5, 0),
        entry("a", 5, 5, 0),
    ];
    assert_eq!(names(&pick_newest(list, 10, Sort::Added)), ["A", "a", "b"]);
}

#[test]
fn cap_keeps_the_best_n() {
    let list: Vec<Entry> = (0..100)
        .map(|i| entry(&format!("f{i:03}"), i, 0, 0))
        .collect();
    let top = pick_newest(list, 3, Sort::Added);
    assert_eq!(names(&top), ["f099", "f098", "f097"]);
}

#[test]
fn zero_and_short_inputs() {
    assert!(pick_newest(vec![entry("a", 1, 1, 0)], 0, Sort::Added).is_empty());
    assert!(pick_newest(Vec::new(), 5, Sort::Name).is_empty());
    assert_eq!(
        pick_newest(vec![entry("a", 1, 1, 0)], 5, Sort::Name).len(),
        1
    );
}

#[test]
fn excluded_items_never_count_against_the_cap() {
    let list = vec![
        entry("new.tmp.crdownload", 90, 90, 0),
        entry("hidden.txt", 80, 80, HIDDEN),
        entry("sys.dll", 70, 70, SYSTEM),
        entry("Desktop.INI", 60, 60, 0),
        entry("keep.txt", 5, 5, 0),
    ];
    assert_eq!(names(&pick_newest(list, 1, Sort::Added)), ["keep.txt"]);
}

#[test]
fn exclusion_rules() {
    for name in [
        "a.crdownload",
        "a.PART",
        "a.partial",
        "a.download",
        "a.OpDownload",
        "DESKTOP.ini",
    ] {
        assert!(is_excluded(name, 0), "{name}");
    }
    for name in [
        "part",
        "a.parts",
        "download",
        "notes.txt",
        "crdownload.exe",
        ".gitignore",
    ] {
        assert!(!is_excluded(name, 0), "{name}");
    }
    assert!(is_excluded("x", HIDDEN));
    assert!(is_excluded("x", SYSTEM | DIRECTORY));
    assert!(!is_excluded("x", DIRECTORY));
}

#[test]
fn folders_are_listed_like_files() {
    let list = vec![entry("dir", 50, 50, DIRECTORY), entry("file", 40, 40, 0)];
    let top = pick_newest(list, 5, Sort::Added);
    assert_eq!(names(&top), ["dir", "file"]);
    assert!(top[0].is_dir && !top[1].is_dir);
}

#[test]
fn cloud_placeholder_attributes() {
    assert!(entry("a", 1, 1, 0x0040_0000).is_cloud_placeholder());
    assert!(entry("a", 1, 1, 0x0004_0000).is_cloud_placeholder());
    assert!(entry("a", 1, 1, 0x1000).is_cloud_placeholder());
    assert!(!entry("a", 1, 1, 0x20).is_cloud_placeholder());
}

#[test]
fn file_time_conversion() {
    assert_eq!(file_time(0, 0), UNIX_EPOCH);
    assert_eq!(file_time(0x019D_B1DE, 0xD53E_8000), UNIX_EPOCH);
    // One second past the epoch is 10,000,000 ticks.
    let ticks = FILETIME_UNIX_EPOCH + 10_000_000;
    assert_eq!(file_time((ticks >> 32) as u32, ticks as u32), at(1));
}

#[test]
fn error_mapping() {
    assert_eq!(win32_code(0x8007_0003u32 as i32), 3);
    assert_eq!(list_error(3), ListError::NotFound);
    assert_eq!(list_error(2), ListError::NotFound);
    assert_eq!(list_error(267), ListError::NotFound);
    assert_eq!(list_error(5), ListError::AccessDenied);
    assert_eq!(list_error(32), ListError::Os(32));
}

/// A temp folder the test owns, removed at the end.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("dbb-folder-list-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn newest_lists_a_real_folder() {
    let tmp = TempDir::new("real");
    std::fs::write(tmp.path().join("a.txt"), b"a").unwrap();
    std::fs::write(tmp.path().join("b.crdownload"), b"b").unwrap();
    std::fs::write(tmp.path().join("desktop.ini"), b"x").unwrap();
    std::fs::create_dir(tmp.path().join("sub")).unwrap();
    let cancel = AtomicBool::new(false);
    let list = newest(tmp.path(), 10, Sort::Name, &cancel).unwrap();
    assert_eq!(names(&list), ["a.txt", "sub"]);
    assert_eq!(list[0].path, tmp.path().join("a.txt"));
    assert!(list[1].is_dir);
    assert!(list[0].modified > UNIX_EPOCH);
    assert_eq!(newest(tmp.path(), 1, Sort::Name, &cancel).unwrap().len(), 1);
}

#[test]
fn newest_reports_a_missing_folder() {
    let tmp = TempDir::new("missing");
    let cancel = AtomicBool::new(false);
    let gone = tmp.path().join("nope");
    assert_eq!(
        newest(&gone, 5, Sort::Added, &cancel),
        Err(ListError::NotFound)
    );
}

#[test]
fn newest_reports_a_file_as_not_found() {
    let tmp = TempDir::new("file");
    let file = tmp.path().join("f.txt");
    std::fs::write(&file, b"x").unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(
        newest(&file, 5, Sort::Added, &cancel),
        Err(ListError::NotFound)
    );
}

#[test]
fn newest_stops_when_cancelled() {
    let tmp = TempDir::new("cancel");
    std::fs::write(tmp.path().join("a.txt"), b"a").unwrap();
    let cancel = AtomicBool::new(true);
    assert_eq!(
        newest(tmp.path(), 5, Sort::Added, &cancel),
        Err(ListError::Cancelled)
    );
}

#[test]
fn the_total_counts_every_listed_kind_of_entry_and_none_of_the_excluded() {
    let mut picker = Picker::new(2, Sort::Name);
    for e in [
        entry("a", 1, 1, 0),
        entry("b", 2, 2, DIRECTORY),
        entry("c", 3, 3, 0),
        entry("desktop.ini", 4, 4, 0),
        entry("secret", 5, 5, HIDDEN),
        entry("movie.crdownload", 6, 6, 0),
    ] {
        picker.push(e);
    }
    assert_eq!(picker.total(), 3, "kept or cut, never the excluded");
    assert_eq!(names(&picker.finish()), ["a", "b"]);
    // A cap of 0 still counts.
    let mut none = Picker::new(0, Sort::Added);
    none.push(entry("x", 1, 1, 0));
    assert_eq!((none.total(), none.finish().len()), (1, 0));
}

#[test]
fn a_name_with_an_unpaired_surrogate_keeps_its_exact_wide_path() {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    let wide_name: Vec<u16> = vec![0x61, 0xD800, 0x62];
    let mut data = WIN32_FIND_DATAW::default();
    data.cFileName[..wide_name.len()].copy_from_slice(&wide_name);
    let got = entry_of(Path::new(r"C:\dir"), &data).expect("an entry");
    let wide_path: Vec<u16> = got.path.as_os_str().encode_wide().collect();
    let expected: Vec<u16> = Path::new(r"C:\dir")
        .join(std::ffi::OsString::from_wide(&wide_name))
        .as_os_str()
        .encode_wide()
        .collect();
    assert_eq!(wide_path, expected, "the path round-trips unchanged");
    assert!(wide_path.ends_with(&wide_name));
    assert_eq!(got.name, "a\u{FFFD}b", "only the label is lossy");
}
