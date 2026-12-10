//! `new_window_index`: the dock menu's jump list worker asks which of the tasks of `dbb_win::jumplist` the "New window"
//! row runs, so that task is left out of the menu.

use dbb_win::jumplist::Destination;

use crate::actions::jumplist::new_window_index;

const IMAGE: &str = r"C:\Apps\Browser\browser.exe";

fn task(label: &str, path: &str, args: Option<&str>, aumid: Option<&str>) -> Destination {
    Destination {
        label: label.into(),
        parsing_name: path.into(),
        args: args.map(Into::into),
        aumid: aumid.map(Into::into),
        ..Destination::default()
    }
}

#[test]
fn the_index_is_the_task_new_window_would_run() {
    let tasks = [
        task("Open settings", IMAGE, Some("--settings"), None),
        task("New private window", IMAGE, Some("--private"), None),
        task("New window", IMAGE, Some("--new-window"), None),
        task("Open a task of another app", r"C:\Other\x.exe", None, None),
    ];
    assert_eq!(new_window_index(None, Some(IMAGE), &tasks), Some(2));
    // The image compares without case and with either slash.
    assert_eq!(
        new_window_index(None, Some("c:/apps/browser/BROWSER.exe"), &tasks),
        Some(2)
    );
}

#[test]
fn no_matching_task_gives_no_index() {
    let tasks = [
        task("Open settings", IMAGE, Some("--settings"), None),
        task("New window", r"C:\Other\x.exe", None, None),
    ];
    assert_eq!(new_window_index(None, Some(IMAGE), &tasks), None);
    assert_eq!(new_window_index(None, Some(IMAGE), &[]), None);
}

#[test]
fn a_packaged_apps_task_without_a_target_is_found_by_its_aumid() {
    let tasks = [
        task("New tab", "", Some("--tab"), Some("Co.App!App")),
        task(
            "New window",
            "",
            Some("--arc-new-window"),
            Some("co.app!app"),
        ),
    ];
    assert_eq!(new_window_index(Some("Co.App!App"), None, &tasks), Some(1));
    assert_eq!(new_window_index(Some("Other.App!App"), None, &tasks), None);
}
