use std::path::PathBuf;

use super::*;

fn item(name: &str, modified: i64) -> Listed {
    Listed {
        file_name: name.to_string(),
        path: PathBuf::from(name),
        modified,
    }
}

fn names(list: &[Listed]) -> Vec<&str> {
    list.iter().map(|l| l.file_name.as_str()).collect()
}

#[test]
fn sorts_newest_first() {
    let list = vec![item("old", 10), item("new", 30), item("mid", 20)];
    assert_eq!(names(&sort_cap(list, 10)), ["new", "mid", "old"]);
}

#[test]
fn caps_to_max() {
    let list: Vec<Listed> = (0..20).map(|i| item(&format!("f{i}"), i)).collect();
    let top = sort_cap(list, 12);
    assert_eq!(top.len(), 12);
    assert_eq!(top[0].file_name, "f19");
    assert_eq!(top[11].file_name, "f8");
}

#[test]
fn zero_max_gives_nothing() {
    assert!(sort_cap(vec![item("a", 1)], 0).is_empty());
}

#[test]
fn ties_order_by_name() {
    let list = vec![item("b", 5), item("a", 5), item("c", 5)];
    assert_eq!(names(&sort_cap(list, 10)), ["a", "b", "c"]);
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
