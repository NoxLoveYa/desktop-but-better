use std::path::PathBuf;

use super::*;

fn item(name: &str, modified: i64) -> Listed {
    Listed {
        file_name: name.to_string(),
        path: PathBuf::from(name),
        modified,
    }
}

/// `take_readable` with a reader that gives every file one byte.
fn taken(list: Vec<Listed>, max: usize) -> Vec<String> {
    take_readable(list, max, |_| Some(vec![1]))
        .into_iter()
        .map(|l| l.file_name)
        .collect()
}

#[test]
fn sorts_newest_first() {
    let list = vec![item("old", 10), item("new", 30), item("mid", 20)];
    assert_eq!(taken(list, 10), ["new", "mid", "old"]);
}

#[test]
fn caps_to_max() {
    let list: Vec<Listed> = (0..20).map(|i| item(&format!("f{i}"), i)).collect();
    let top = taken(list, 12);
    assert_eq!(top.len(), 12);
    assert_eq!(top[0], "f19");
    assert_eq!(top[11], "f8");
}

#[test]
fn zero_max_gives_nothing_and_reads_nothing() {
    let mut reads = 0;
    let out = take_readable(vec![item("a", 1)], 0, |_| {
        reads += 1;
        Some(vec![])
    });
    assert!(out.is_empty());
    assert_eq!(reads, 0);
}

#[test]
fn ties_order_by_name() {
    let list = vec![item("b", 5), item("a", 5), item("c", 5)];
    assert_eq!(taken(list, 10), ["a", "b", "c"]);
}

#[test]
fn an_unreadable_link_is_replaced_by_the_next_older_one() {
    let list: Vec<Listed> = (0..6).map(|i| item(&format!("f{i}"), i)).collect();
    let mut tried = Vec::new();
    let out = take_readable(list, 3, |p| {
        tried.push(p.to_string_lossy().into_owned());
        (p != Path::new("f4")).then(|| p.as_os_str().as_encoded_bytes().to_vec())
    });
    let names: Vec<&str> = out.iter().map(|l| l.file_name.as_str()).collect();
    assert_eq!(names, ["f5", "f3", "f2"]);
    assert_eq!(out[1].bytes, b"f3");
    // Nothing past the third readable link is read.
    assert_eq!(tried, ["f5", "f4", "f3", "f2"]);
}

fn find_data(name: &str, attributes: u32, size: u32) -> WIN32_FIND_DATAW {
    let mut data = WIN32_FIND_DATAW {
        dwFileAttributes: attributes,
        nFileSizeLow: size,
        ..Default::default()
    };
    for (slot, unit) in data.cFileName.iter_mut().zip(name.encode_utf16()) {
        *slot = unit;
    }
    data
}

#[test]
fn listing_skips_directories_reparse_points_and_big_files() {
    let dir = Path::new(r"C:\Recent");
    let ok = listed(dir, &find_data("a.lnk", 0, 100)).expect("plain link");
    assert_eq!(ok.file_name, "a");
    assert_eq!(ok.path, dir.join("a.lnk"));
    assert!(listed(
        dir,
        &find_data("a.lnk", FILE_ATTRIBUTE_REPARSE_POINT.0, 100)
    )
    .is_none());
    assert!(listed(dir, &find_data("a.lnk", FILE_ATTRIBUTE_DIRECTORY.0, 100)).is_none());
    assert!(listed(dir, &find_data("a.lnk", 0, MAX_LINK_BYTES)).is_some());
    assert!(listed(dir, &find_data("a.lnk", 0, MAX_LINK_BYTES + 1)).is_none());
    assert!(listed(dir, &find_data("a.txt", 0, 100)).is_none());
}

#[test]
fn a_link_longer_than_the_cap_is_dropped_by_the_read() {
    let dir = std::env::temp_dir().join(format!("dbb-recent-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, len: usize| {
        let p = dir.join(name);
        std::fs::write(&p, vec![7u8; len]).unwrap();
        p
    };
    let at_cap = write("cap.lnk", MAX_LINK_BYTES as usize);
    let over = write("over.lnk", MAX_LINK_BYTES as usize + 1);
    let small = write("small.lnk", 10);
    assert_eq!(
        read_link(&at_cap).map(|b| b.len()),
        Some(MAX_LINK_BYTES as usize)
    );
    assert_eq!(read_link(&over), None);
    assert_eq!(read_link(&small), Some(vec![7u8; 10]));
    assert_eq!(read_link(&dir.join("missing.lnk")), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tracking_defaults_on() {
    assert!(decide(None, None, None));
    assert!(decide(Some(0), Some(0), Some(1)));
}

#[test]
fn tracking_off_by_policy_or_toggle() {
    assert!(!decide(Some(1), None, None));
    assert!(!decide(None, Some(1), None));
    assert!(!decide(None, None, Some(0)));
    assert!(!decide(Some(1), Some(1), Some(0)));
}

#[test]
fn strips_lnk_in_any_case() {
    assert_eq!(strip_lnk("Report.lnk"), Some("Report"));
    assert_eq!(strip_lnk("Report.LNK"), Some("Report"));
    assert_eq!(strip_lnk("a.b.lnk"), Some("a.b"));
}

#[test]
fn strip_lnk_rejects_other_names() {
    assert_eq!(strip_lnk(".lnk"), None);
    assert_eq!(strip_lnk("lnk"), None);
    assert_eq!(strip_lnk("a.lnkx"), None);
    assert_eq!(strip_lnk("é.lnk"), Some("é"));
    assert_eq!(strip_lnk("日本"), None);
}

/// Live read of the owner's Recent folder; prints counts only. Run with `--ignored`.
#[test]
#[ignore = "reads the real Recent folder"]
fn live_recent_count() {
    let start = std::time::Instant::now();
    let links = read(12);
    println!(
        "recent: tracking_on={} links={} bytes={} in {:?}",
        tracking_on(),
        links.len(),
        links.iter().map(|l| l.bytes.len()).sum::<usize>(),
        start.elapsed()
    );
    assert!(links.windows(2).all(|w| w[0].modified >= w[1].modified));
    assert!(links.len() <= 12);
}
