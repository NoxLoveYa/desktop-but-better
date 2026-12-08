use std::time::{Duration, Instant};

use super::modules::is_outside;
use super::watch::{report, wait_ms, Debounce, DEBOUNCE};
use super::{canonical_words, clsid_of, enumerate, join_within, CplItem};

fn words(s: &str) -> Vec<String> {
    canonical_words(s)
}

#[test]
fn canonical_words_drop_the_company_and_split_camel_case() {
    assert_eq!(words("Microsoft.DeviceManager"), ["device", "manager"]);
    assert_eq!(
        words("Microsoft.NetworkAndSharingCenter"),
        ["network", "and", "sharing", "center"]
    );
    assert_eq!(words("Microsoft.AutoPlay"), ["auto", "play"]);
}

#[test]
fn canonical_words_keep_capital_runs_and_digits() {
    assert_eq!(
        words("Microsoft.BitLockerDriveEncryption"),
        ["bit", "locker", "drive", "encryption"]
    );
    assert_eq!(
        words("Microsoft.iSCSIInitiator"),
        ["i", "scsi", "initiator"]
    );
    assert_eq!(words("Microsoft.Windows11Update"), ["windows11", "update"]);
    assert_eq!(words("Microsoft.Mouse2"), ["mouse2"]);
}

#[test]
fn canonical_words_edge_shapes() {
    assert_eq!(
        words("DeviceManager"),
        ["device", "manager"],
        "no company to drop"
    );
    assert_eq!(
        words("Microsoft.Windows.Firewall"),
        ["windows", "firewall"],
        "only the first segment is the company"
    );
    assert!(words("").is_empty());
    assert!(words("Microsoft.").is_empty());
    assert_eq!(words("Microsoft.Zoom_Level"), ["zoom", "level"]);
}

const CLSID: &str = "{A8A91A66-3A7D-4424-8D24-04E180695C7A}";

#[test]
fn clsid_of_reads_the_trailing_guid() {
    assert_eq!(
        clsid_of(&format!(
            "::{{26EE0668-A00A-44D7-9371-BEB064C98683}}\\0\\::{CLSID}"
        )),
        Some(CLSID)
    );
    assert_eq!(clsid_of(&format!("::{CLSID}")), Some(CLSID));
}

#[test]
fn clsid_of_rejects_everything_else() {
    assert_eq!(clsid_of(""), None);
    assert_eq!(
        clsid_of("::{26EE0668-A00A-44D7-9371-BEB064C98683}\\0\\C:\\Windows\\System32\\main.cpl"),
        None
    );
    assert_eq!(
        clsid_of(&format!("::{CLSID}\\sub")),
        None,
        "the GUID must run to the end"
    );
    assert_eq!(clsid_of("::{not-a-guid}"), None);
    assert_eq!(
        clsid_of("::{A8A91A66-3A7D-4424-8D24-04E180695C7}"),
        None,
        "a group is too short"
    );
    assert_eq!(
        clsid_of("::{A8A91A66-3A7D-4424-8D24-04E180695C7G}"),
        None,
        "not hex"
    );
    assert_eq!(clsid_of(CLSID), None, "no `::` before it");
}

#[test]
fn debounce_waits_forever_until_a_change() {
    let t0 = Instant::now();
    let mut d = Debounce::default();
    assert_eq!(d.timeout(t0), None);
    assert!(!d.take_due(t0 + DEBOUNCE * 10));
}

#[test]
fn debounce_fires_two_seconds_after_the_last_change() {
    let t0 = Instant::now();
    let mut d = Debounce::default();
    d.mark(t0);
    assert_eq!(d.timeout(t0), Some(DEBOUNCE));
    d.mark(t0 + Duration::from_millis(1500));
    assert_eq!(d.timeout(t0 + Duration::from_millis(1500)), Some(DEBOUNCE));
    assert!(
        !d.take_due(t0 + Duration::from_millis(3000)),
        "the second change moved the deadline"
    );
    assert!(d.take_due(t0 + Duration::from_millis(3500)));
    assert!(
        !d.take_due(t0 + Duration::from_millis(9000)),
        "due only once"
    );
    assert_eq!(d.timeout(t0 + Duration::from_millis(9000)), None);
}

#[test]
fn wait_ms_rounds_up_and_waits_forever_when_clean() {
    assert_eq!(wait_ms(None), u32::MAX, "INFINITE");
    assert_eq!(wait_ms(Some(Duration::ZERO)), 0);
    assert_eq!(wait_ms(Some(Duration::from_millis(1999))), 1999);
    assert_eq!(wait_ms(Some(Duration::from_micros(1500))), 2);
}

fn item(id: &str) -> CplItem {
    CplItem {
        id: id.into(),
        name: id.to_uppercase(),
        canonical: None,
    }
}

#[test]
fn dedupe_keeps_the_first_of_each_id() {
    let mut second = item("b");
    second.name = "other".into();
    let out = enumerate::dedupe(vec![item("a"), item("b"), second, item("a"), item("c")]);
    let ids: Vec<&str> = out.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["a", "b", "c"]);
    assert_eq!(out[1].name, "B");
}

#[test]
fn placeholder_names_are_skipped() {
    assert!(enumerate::is_placeholder_name(""));
    assert!(enumerate::is_placeholder_name("  "));
    assert!(enumerate::is_placeholder_name(
        "::{98F2AB62-0E29-4E4C-8EE7-B542E66740B1}"
    ));
    assert!(!enumerate::is_placeholder_name("Power Options"));
}

#[test]
fn all_items_child_is_told_by_its_trailing_zero_segment() {
    assert!(enumerate::is_all_items_id(
        "::{26EE0668-A00A-44D7-9371-BEB064C98683}\\0"
    ));
    assert!(!enumerate::is_all_items_id(
        "::{26EE0668-A00A-44D7-9371-BEB064C98683}\\0\\::{A8A91A66-3A7D-4424-8D24-04E180695C7A}"
    ));
    assert!(!enumerate::is_all_items_id(
        "::{26EE0668-A00A-44D7-9371-BEB064C98683}\\1"
    ));
}

#[test]
fn report_sends_changes_and_resends_after_a_failure() {
    use std::cell::RefCell;

    use super::CplEvent;

    let sent = RefCell::new(Vec::new());
    let notify = |e: CplEvent| {
        sent.borrow_mut().push(match e {
            CplEvent::List(l) => format!("list {}", l.len()),
            CplEvent::Failed(e) => format!("failed {e}"),
        });
    };
    let mut last = None;
    let list = || Ok(vec![item("a"), item("b")]);
    report(list(), &notify, &mut last);
    report(list(), &notify, &mut last);
    assert_eq!(
        *sent.borrow(),
        ["list 2"],
        "an equal list is not sent twice"
    );
    report(Err("boom".into()), &notify, &mut last);
    assert!(last.is_none(), "a failure forgets the last list");
    report(list(), &notify, &mut last);
    assert_eq!(*sent.borrow(), ["list 2", "failed boom", "list 2"]);
}

#[test]
fn modules_outside_the_windows_directory_are_told_apart() {
    let win = r"C:\WINDOWS";
    assert!(!is_outside(r"C:\Windows\System32\shell32.dll", win));
    assert!(!is_outside(r"\\?\c:\windows\winsxs\x\comctl32.dll", win));
    assert!(is_outside(r"C:\Program Files\Vendor\ext.dll", win));
    assert!(
        is_outside(r"C:\Windows.old\x.dll", win),
        "a sibling folder that starts with the same letters is outside"
    );
    assert!(is_outside(r"D:\Windows\x.dll", win));
    assert!(
        !is_outside(r"C:\Windows\x.dll", r"C:\Windows\"),
        "trailing slash"
    );
}

#[test]
fn join_within_joins_a_finished_thread_and_leaks_a_hung_one() {
    let done = std::thread::spawn(|| {});
    assert!(join_within(done, Duration::from_secs(5)));

    let (release, hold) = std::sync::mpsc::channel::<()>();
    let hung = std::thread::spawn(move || {
        let _ = hold.recv();
    });
    let t = Instant::now();
    assert!(!join_within(hung, Duration::from_millis(100)));
    assert!(t.elapsed() < Duration::from_secs(2), "the wait is bounded");
    let _ = release.send(());
}

/// Live (reads the shell and the registry; opens nothing): `cargo test -p dbb-win control_panel -- --ignored --nocapture`.
#[test]
#[ignore = "reads the live Control Panel folder; prints numbers"]
fn live_list_ms_modules_and_parse() {
    live::run();
}

/// Live: the worker reports a list, stays parked (no second event), and `drop` ends and joins it.
#[test]
#[ignore = "reads the live Control Panel folder"]
fn live_watcher_reports_once_and_stops_on_drop() {
    let (tx, rx) = std::sync::mpsc::channel();
    let watcher = super::start(move |event| {
        let _ = tx.send(event);
    });
    match rx.recv_timeout(Duration::from_secs(20)).expect("an event") {
        super::CplEvent::List(list) => println!("watcher list: {} items", list.len()),
        super::CplEvent::Failed(e) => panic!("worker failed: {e}"),
    }
    assert!(
        rx.recv_timeout(Duration::from_millis(500)).is_err(),
        "nothing changed, so nothing more is reported"
    );
    let t = Instant::now();
    drop(watcher);
    println!("watcher stopped in {:?}", t.elapsed());
    assert!(t.elapsed() < Duration::from_secs(2));
}

mod live {
    use std::time::Instant;

    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
    use windows::Win32::System::ProcessStatus::EnumProcessModules;
    use windows::Win32::System::Threading::GetCurrentProcess;

    use super::{canonical_words, enumerate};

    fn modules() -> Vec<String> {
        let mut handles = vec![HMODULE::default(); 2048];
        let mut needed = 0u32;
        // SAFETY: the buffer size in bytes is passed; `needed` outlives the call.
        unsafe {
            let bytes = (handles.len() * size_of::<HMODULE>()) as u32;
            EnumProcessModules(
                GetCurrentProcess(),
                handles.as_mut_ptr(),
                bytes,
                &mut needed,
            )
            .expect("EnumProcessModules");
        }
        handles.truncate(needed as usize / size_of::<HMODULE>());
        handles
            .into_iter()
            .map(|h| {
                let mut buf = [0u16; 1024];
                // SAFETY: `buf` is a valid slice for the call.
                let n = unsafe { GetModuleFileNameW(Some(h), &mut buf) } as usize;
                String::from_utf16_lossy(&buf[..n])
            })
            .collect()
    }

    pub(super) fn run() {
        let before = modules();
        // SAFETY: balanced below.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .expect("CoInitializeEx");
        let t = Instant::now();
        let cold = enumerate::list().expect("cold enumeration");
        let cold_ms = t.elapsed().as_secs_f64() * 1000.0;
        let after = modules();
        let t = Instant::now();
        let warm = enumerate::list().expect("warm enumeration");
        let warm_ms = t.elapsed().as_secs_f64() * 1000.0;
        println!(
            "control panel items: {} (cold {cold_ms:.1} ms, warm {warm_ms:.1} ms; warm count {})",
            cold.len(),
            warm.len()
        );
        for item in cold.iter().take(10) {
            println!(
                "  id={:?} name={:?} canonical={:?}",
                item.id, item.name, item.canonical
            );
        }
        report_root();
        report_parse(&cold);
        for item in cold.iter().filter(|i| i.canonical.is_none()) {
            println!("  no canonical name: id={:?} name={:?}", item.id, item.name);
        }
        let with_canonical: Vec<_> = cold.iter().filter_map(|i| i.canonical.as_deref()).collect();
        println!(
            "canonical names found: {} of {}",
            with_canonical.len(),
            cold.len()
        );
        for c in &with_canonical {
            println!("  {c} -> {:?}", canonical_words(c));
        }
        report_modules(&before, &after);
        // SAFETY: balances the `CoInitializeEx` above; no COM object of this thread is alive.
        unsafe { CoUninitialize() };
        assert!(!cold.is_empty());
    }

    /// What the known folder itself enumerates: items, or the category view's categories.
    fn report_root() {
        let root = enumerate::open_root().expect("root");
        let children = enumerate::read_children(&root).expect("children");
        println!("known folder children: {}", children.len());
        for child in children.iter().take(10) {
            println!("  root child: {:?}", enumerate::read_item(child));
        }
    }

    fn report_parse(items: &[super::CplItem]) {
        let failed: Vec<&str> = items
            .iter()
            .filter(|i| !enumerate::parses(&i.id))
            .map(|i| i.id.as_str())
            .collect();
        println!(
            "SHCreateItemFromParsingName: {} of {} ids parsed; failed: {failed:?}",
            items.len() - failed.len(),
            items.len()
        );
        assert!(failed.is_empty(), "the list keeps only ids that parse");
    }

    fn report_modules(before: &[String], after: &[String]) {
        let windir = std::env::var("WINDIR").unwrap_or_default().to_lowercase();
        let new: Vec<&String> = after.iter().filter(|m| !before.contains(m)).collect();
        let outside: Vec<&&String> = new
            .iter()
            .filter(|m| !m.to_lowercase().starts_with(&windir))
            .collect();
        println!(
            "modules loaded during enumeration: {} ({} outside %WINDIR%)",
            new.len(),
            outside.len()
        );
        for m in &new {
            println!("  {m}");
        }
        for m in &outside {
            println!("  OUTSIDE WINDIR: {m}");
        }
    }
}
