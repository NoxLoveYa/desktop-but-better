use super::*;

fn raw(pid: u32, name: &str, path: Option<&str>, memory: Option<u64>, windows: usize) -> RawProc {
    let image = path
        .and_then(|p| p.rsplit('\\').next())
        .unwrap_or("x.exe")
        .to_owned();
    RawProc {
        pid,
        created: u64::from(pid) * 10,
        name: name.to_owned(),
        image,
        path: path.map(str::to_owned),
        memory,
        windows,
        elevated: false,
    }
}

fn item(name: &str, image: &str, memory: Option<u64>) -> ProcItem {
    ProcItem {
        key: format!("proc:c:\\{}", image.to_lowercase()),
        name: name.to_owned(),
        image: image.to_owned(),
        path: Some(format!("C:\\{image}")),
        procs: vec![ProcRef { pid: 1, created: 1 }],
        memory,
        windows: 0,
        admin: Vec::new(),
    }
}

fn names(rows: &[ProcItem]) -> Vec<&str> {
    rows.iter().map(|r| r.name.as_str()).collect()
}

const MB: u64 = 1024 * 1024;

#[test]
fn grouping_by_path() {
    let list = [
        raw(
            10,
            "chrome",
            Some(r"C:\Chrome\chrome.exe"),
            Some(100 * MB),
            0,
        ),
        raw(
            11,
            "Google Chrome",
            Some(r"C:\Chrome\chrome.exe"),
            Some(50 * MB),
            2,
        ),
        raw(12, "Notepad", Some(r"C:\Windows\Notepad.exe"), Some(MB), 1),
        raw(13, "chrome", Some(r"c:\chrome\CHROME.exe"), None, 1),
    ];
    let groups = group(&list);
    assert_eq!(groups.len(), 2);
    let chrome = &groups[0];
    assert_eq!(chrome.key, r"proc:c:\chrome\chrome.exe");
    assert_eq!(chrome.name, "Google Chrome");
    assert_eq!(chrome.procs.len(), 3);
    assert_eq!(
        chrome.procs[1],
        ProcRef {
            pid: 11,
            created: 110
        }
    );
    assert_eq!(chrome.memory, Some(150 * MB));
    assert_eq!(chrome.windows, 3);
    assert_eq!(groups[1].name, "Notepad");
}

#[test]
fn grouping_without_a_path_uses_the_file_name() {
    let mut p = raw(5, "tool", None, None, 0);
    p.image = "Tool.EXE".to_owned();
    let mut q = raw(6, "tool", None, None, 0);
    q.image = "tool.exe".to_owned();
    let groups = group(&[p, q]);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].key, "proc:tool.exe");
    assert_eq!(groups[0].memory, None);
}

#[test]
fn a_group_keeps_which_of_its_processes_are_elevated() {
    let mut a = raw(1, "svc", Some(r"C:\a.exe"), None, 0);
    a.elevated = true;
    let b = raw(2, "svc", Some(r"C:\a.exe"), None, 0);
    let mixed = &group(&[b.clone(), a.clone()])[0];
    let (ref_a, ref_b) = (
        ProcRef {
            pid: 1,
            created: 10,
        },
        ProcRef {
            pid: 2,
            created: 20,
        },
    );
    assert!(mixed.has_admin() && !mixed.all_admin());
    assert_eq!(mixed.admin, [ref_a]);
    assert_eq!(mixed.normal(), [ref_b]);
    let all = &group(&[a.clone()])[0];
    assert!(all.has_admin() && all.all_admin() && all.normal().is_empty());
    let none = &group(&[b])[0];
    assert!(!none.has_admin() && !none.all_admin());
    assert_eq!(none.normal(), [ref_b]);
    // `kill 1` is that process alone: it is elevated, `kill 2` is not.
    let rows = rank(&group(&[a, raw(2, "svc", Some(r"C:\a.exe"), None, 0)]), "1");
    assert!(rows[0].all_admin(), "{rows:?}");
    let rows = rank(&group(&[raw(2, "svc", Some(r"C:\a.exe"), None, 0)]), "2");
    assert!(!rows[0].has_admin());
}

#[test]
fn memory_text_uses_the_decimal_separator() {
    assert_eq!(memory_text(512, '.'), "512 B");
    assert_eq!(memory_text(24 * MB, '.'), "24 MB");
    assert_eq!(memory_text(2254857830, '.'), "2.1 GB");
    assert_eq!(memory_text(2254857830, ','), "2,1 GB");
    assert_eq!(memory_text(1536 * 1024, ','), "1,5 MB");
    assert_eq!(memory_text(0, '.'), "0 B");
    assert_eq!(memory_text(1023 * MB + MB / 2 + 1, '.'), "1.0 GB");
    assert_eq!(memory_text(10 * 1024 * MB, '.'), "10 GB");
}

#[test]
fn detail_text() {
    let mut chrome = item("Chrome", "chrome.exe", Some(2254857830));
    chrome.procs = (0..31).map(|pid| ProcRef { pid, created: 1 }).collect();
    assert_eq!(
        detail(&chrome, ','),
        "chrome.exe \u{b7} 31 processes \u{b7} 2,1 GB"
    );
    let mut notepad = item("Notepad", "notepad.exe", Some(24 * MB));
    notepad.procs = vec![ProcRef {
        pid: 4312,
        created: 1,
    }];
    assert_eq!(
        detail(&notepad, '.'),
        "notepad.exe \u{b7} PID 4312 \u{b7} 24 MB"
    );
    notepad.memory = None;
    notepad.admin = notepad.procs.clone();
    assert_eq!(
        detail(&notepad, '.'),
        "notepad.exe \u{b7} PID 4312 \u{b7} Administrator"
    );
}

#[test]
fn default_selection_needs_two_characters() {
    assert!(!selects_first(""));
    assert!(!selects_first("c"));
    assert!(!selects_first(" c- "));
    assert!(selects_first("ch"));
    assert!(selects_first("4312"));
}

#[test]
fn empty_argument_lists_the_eight_biggest() {
    let items: Vec<ProcItem> = (0..12)
        .map(|i| item(&format!("P{i}"), &format!("p{i}.exe"), Some(i * MB)))
        .collect();
    let rows = rank(&items, "  ");
    assert_eq!(rows.len(), MAX_PROCS);
    assert_eq!(
        names(&rows),
        ["P11", "P10", "P9", "P8", "P7", "P6", "P5", "P4"]
    );
}

#[test]
fn names_match_exact_to_substring_without_fuzzy() {
    let items = [
        item("Notepad Plus", "npp.exe", Some(MB)),
        item("My Notepad", "my.exe", Some(MB)),
        item("Notepad", "notepad.exe", Some(MB)),
        item("Calculator", "calc.exe", Some(MB)),
        item("Network Pad Tool", "x.exe", Some(MB)),
    ];
    let rows = rank(&items, "notepad");
    assert_eq!(names(&rows), ["Notepad", "Notepad Plus", "My Notepad"]);
    assert!(rank(&items, "ntpd").is_empty());
}

#[test]
fn the_file_name_is_a_keyword_with_a_penalty() {
    let items = [
        item("Windows Terminal", "wt.exe", None),
        item("Wtf Tool", "tool.exe", None),
    ];
    // "wt": the name "Wtf Tool" is a prefix (888); the file name "wt" is exact (1000 - 150 = 850).
    assert_eq!(names(&rank(&items, "wt")), ["Wtf Tool", "Windows Terminal"]);
    assert_eq!(names(&rank(&items, "WT.EXE")), Vec::<&str>::new());
}

#[test]
fn ties_go_to_the_larger_memory() {
    let items = [
        item("Helper A", "a.exe", Some(MB)),
        item("Helper B", "b.exe", Some(9 * MB)),
        item("Helper C", "c.exe", None),
    ];
    assert_eq!(
        names(&rank(&items, "helper")),
        ["Helper B", "Helper A", "Helper C"]
    );
}

#[test]
fn at_most_eight_rows() {
    let items: Vec<ProcItem> = (0..20)
        .map(|i| item(&format!("Helper {i}"), &format!("h{i}.exe"), Some(MB)))
        .collect();
    assert_eq!(rank(&items, "helper").len(), MAX_PROCS);
}

#[test]
fn a_number_gives_that_process_first() {
    let list = [
        raw(
            4312,
            "Notepad",
            Some(r"C:\Windows\notepad.exe"),
            Some(24 * MB),
            1,
        ),
        raw(20, "Chrome", Some(r"C:\c\chrome.exe"), Some(10 * MB), 0),
        raw(21, "Chrome", Some(r"C:\c\chrome.exe"), Some(20 * MB), 1),
    ];
    let groups = group(&list);
    let rows = rank(&groups, "4312");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, "pid:4312");
    assert_eq!(
        rows[0].procs,
        [ProcRef {
            pid: 4312,
            created: 43120
        }]
    );
    assert_eq!(rows[0].memory, Some(24 * MB));
    // A process inside a group: its row, memory unknown.
    let inner = rank(&groups, "21");
    assert_eq!(inner[0].key, "pid:21");
    assert_eq!(inner[0].procs.len(), 1);
    assert_eq!(inner[0].memory, None);
    assert_eq!(inner[0].name, "Chrome");
    // An unknown number is an ordinary search.
    assert!(rank(&groups, "9999").is_empty());
}
