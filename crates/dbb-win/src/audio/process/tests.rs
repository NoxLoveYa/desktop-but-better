use super::*;

fn facts(pid: u32, parent: u32, created: u64, image: &str) -> Facts {
    Facts {
        pid,
        parent,
        created,
        image: Some(image.to_string()),
    }
}

const WEBVIEW: &str =
    r"C:\Program Files (x86)\Microsoft\EdgeWebView\Application\126\msedgewebview2.exe";
const TEAMS: &str = r"C:\Program Files\WindowsApps\MSTeams\ms-teams.exe";

/// A lookup over a fixed process table.
fn table(all: Vec<Facts>) -> impl Fn(u32) -> Option<Facts> {
    move |pid| all.iter().find(|f| f.pid == pid).cloned()
}

#[test]
fn a_webview_process_is_attributed_to_its_older_parent() {
    let start = facts(30, 20, 300, WEBVIEW);
    let lookup = table(vec![facts(20, 10, 200, TEAMS)]);
    assert_eq!(host_of(&start, lookup).map(|f| f.pid), Some(20));
}

#[test]
fn the_walk_passes_webview_parents() {
    let start = facts(40, 30, 400, WEBVIEW);
    let lookup = table(vec![
        facts(30, 20, 300, WEBVIEW),
        facts(20, 10, 200, WEBVIEW),
        facts(10, 1, 100, TEAMS),
    ]);
    assert_eq!(host_of(&start, lookup).map(|f| f.pid), Some(10));
}

#[test]
fn a_younger_parent_is_a_reused_pid() {
    let start = facts(30, 20, 300, WEBVIEW);
    // Pid 20 was created after the child: the real parent exited and its pid went to another process.
    assert_eq!(
        host_of(&start, table(vec![facts(20, 10, 301, TEAMS)])),
        None
    );
    assert_eq!(
        host_of(&start, table(vec![facts(20, 10, 300, TEAMS)])),
        None,
        "the same time is not older"
    );
}

#[test]
fn the_walk_stops_after_four_steps() {
    let start = facts(50, 40, 500, WEBVIEW);
    let chain = |host_at: u32| {
        // 40, 30, 20, 10 are webview processes except the one at `host_at`.
        (1..=4u32)
            .map(|i| {
                let pid = 50 - i * 10;
                let image = if pid == host_at { TEAMS } else { WEBVIEW };
                facts(pid, pid - 10, u64::from(pid) * 10, image)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        host_of(&start, table(chain(10))).map(|f| f.pid),
        Some(10),
        "the fourth parent is still followed"
    );
    assert_eq!(
        host_of(&start, table(chain(0))),
        None,
        "four webview parents: no host"
    );
}

#[test]
fn a_chain_that_breaks_has_no_host() {
    let start = facts(30, 20, 300, WEBVIEW);
    assert_eq!(
        host_of(&start, table(vec![])),
        None,
        "the parent is gone or not readable"
    );
    let looping = facts(30, 30, 300, WEBVIEW);
    assert_eq!(
        host_of(&looping, table(vec![looping.clone()])),
        None,
        "a process is not its own parent"
    );
}

#[test]
fn only_a_webview_process_walks() {
    let teams = facts(20, 10, 200, TEAMS);
    assert_eq!(
        host_of(
            &teams,
            table(vec![facts(10, 1, 100, "C:\\Windows\\explorer.exe")])
        ),
        None
    );
    let unknown = Facts {
        image: None,
        ..facts(20, 10, 200, "")
    };
    assert_eq!(
        host_of(&unknown, table(vec![facts(10, 1, 100, TEAMS)])),
        None
    );
}

#[test]
fn the_image_name_is_compared_without_case_or_folder() {
    assert!(is_webview(Some(r"C:\x\MSEdgeWebView2.EXE")));
    assert!(is_webview(Some("msedgewebview2.exe")));
    assert!(!is_webview(Some(r"C:\x\msedgewebview2.exe.bak")));
    assert!(!is_webview(Some(r"C:\msedgewebview2.exe\other.exe")));
    assert!(!is_webview(None));
}
