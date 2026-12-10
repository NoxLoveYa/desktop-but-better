use super::*;
use crate::apps::AppId;
use crate::launcher::testutil::FakeWinEnv;

fn info(pid: u32, image: &str, elevated: bool) -> ProcInfo {
    ProcInfo {
        pid,
        created: u64::from(pid) * 10,
        image: image.into(),
        path: Some(format!(r"C:\apps\{image}")),
        description: None,
        memory: Some(1 << 20),
        elevated,
    }
}

fn entry(hwnd: isize, app: &str) -> SwitchEntry {
    SwitchEntry {
        hwnd,
        app: AppId::from_path(app).unwrap(),
        title: "t".into(),
        monitor: "A".into(),
        minimized: false,
    }
}

fn r(pid: u32) -> ProcRef {
    ProcRef {
        pid,
        created: u64::from(pid) * 10,
    }
}

/// Two windows of `notes.exe` (pid 100), one of a packaged app whose frame hosts pid 300.
fn owners() -> Owners {
    let mut env = FakeWinEnv::default();
    env.names.insert(
        AppId::from_path(r"C:\apps\notes.exe").unwrap(),
        "Notes".into(),
    );
    env.names.insert(
        AppId::from_path(r"C:\apps\calc.exe").unwrap(),
        "Calculator".into(),
    );
    env.pids.insert(1, vec![100]);
    env.pids.insert(2, vec![100]);
    env.pids.insert(3, vec![300]);
    Owners::collect(
        &[
            entry(1, r"C:\apps\notes.exe"),
            entry(2, r"C:\apps\notes.exe"),
            entry(3, r"C:\apps\calc.exe"),
        ],
        &mut env,
    )
}

#[test]
fn a_process_gets_the_name_and_window_count_of_the_model() {
    let list = [
        info(100, "notes.exe", false),
        info(200, "helper.exe", false),
        info(300, "calc.exe", false),
    ];
    let raw = join(&list, &owners());
    let rows: Vec<_> = raw.iter().map(|p| (p.name.as_str(), p.windows)).collect();
    assert_eq!(
        rows,
        [("Notes", 2), ("helper", 0), ("Calculator", 1)],
        "a packaged app's frame counts for its content process (pid 300), the file name stands in without a window"
    );
}

#[test]
fn the_description_names_a_process_without_a_window() {
    let mut p = info(200, "helper.exe", false);
    p.description = Some("Helper Service".into());
    assert_eq!(
        join(&[p.clone()], &Owners::default())[0].name,
        "Helper Service"
    );
    p.description = Some("  ".into());
    assert_eq!(join(&[p], &Owners::default())[0].name, "helper");
}

#[test]
fn programs_group_by_image_path_with_their_windows_summed() {
    let mut procs = Procs::default();
    let token = procs.begin();
    assert!(procs.answered(
        token,
        vec![
            info(100, "notes.exe", false),
            info(101, "notes.exe", false),
            info(200, "helper.exe", true),
        ],
    ));
    procs.set_owners(owners());
    let items = procs.items().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].procs.len(), 2);
    assert_eq!(items[0].name, "Notes");
    assert_eq!(items[0].windows, 2);
    assert!(items[1].all_admin());
    assert_eq!(procs.windows_of(&[r(100), r(101), r(100)]), [1, 2]);
    assert!(procs.windows_of(&[r(200)]).is_empty());
}

#[test]
fn a_close_request_names_windows_of_the_listed_process_with_the_same_creation_time_only() {
    let mut procs = Procs::default();
    let token = procs.begin();
    procs.answered(token, vec![info(100, "notes.exe", false)]);
    procs.set_owners(owners());
    assert_eq!(procs.windows_of(&[r(100)]), [1, 2]);
    // The pid's windows belong to the process the user was shown; a reused pid (another creation time) owns none of
    // them for this request.
    let reused = ProcRef {
        pid: 100,
        created: 999,
    };
    assert!(procs.windows_of(&[reused]).is_empty());
    assert_eq!(procs.windows_of(&[reused, r(100)]), [1, 2]);
    // A pid the listing does not hold, and no listing at all.
    assert!(procs.windows_of(&[r(300)]).is_empty());
    assert!(Procs::default().windows_of(&[r(100)]).is_empty());
}

#[test]
fn a_stale_listing_is_dropped_and_a_close_clears_everything() {
    let mut procs = Procs::default();
    let old = procs.begin();
    let new = procs.begin();
    assert!(!procs.answered(old, vec![info(1, "a.exe", false)]));
    assert!(procs.items().is_none());
    assert!(procs.answered(new, vec![info(2, "b.exe", false)]));
    assert_eq!(procs.items().unwrap().len(), 1);
    let again = procs.begin();
    procs.clear();
    assert!(
        !procs.answered(again, vec![info(3, "c.exe", false)]),
        "on its way when the panel closed"
    );
    assert!(procs.items().is_none());
}

#[test]
fn only_processes_the_listing_shows_as_elevated_may_go_to_taskkill() {
    let mut procs = Procs::default();
    let token = procs.begin();
    procs.answered(
        token,
        vec![
            info(100, "notes.exe", false),
            info(200, "tool.exe", true),
            info(300, "explorer.exe", true),
        ],
    );
    let wrong_time = ProcRef {
        pid: 200,
        created: 1,
    };
    assert_eq!(
        procs.elevated_in_list(&[r(100), r(200), r(999), wrong_time, r(300), r(4)]),
        [r(200)],
        "not elevated, not listed, another creation time, on the deny list, a system pid"
    );
    assert!(Procs::default().elevated_in_list(&[r(200)]).is_empty());
}

#[test]
fn a_refused_end_names_the_program_once_by_the_listing() {
    let mut procs = Procs::default();
    let token = procs.begin();
    procs.answered(
        token,
        vec![info(100, "notes.exe", false), info(101, "notes.exe", false)],
    );
    procs.set_owners(owners());
    let failures = procs.refused(&[r(100), r(101), r(555)]);
    assert_eq!(
        failures,
        [Failure::Refused {
            key: r"proc:c:\apps\notes.exe".into(),
            name: "Notes".into()
        }]
    );
    assert_eq!(failures[0].text(), "Windows refused to end Notes.");
    assert_eq!(failures[0].key(), r"proc:c:\apps\notes.exe");
    assert_eq!(Failure::Read.text(), "Could not read the running programs.");
    assert_eq!(Failure::Read.key(), "");
}
