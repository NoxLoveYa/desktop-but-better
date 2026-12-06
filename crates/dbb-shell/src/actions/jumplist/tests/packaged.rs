//! A packaged app's link (Arc, Dia): an AppsFolder target, the arguments only as a property, a made-up path.

use super::{arc_packaged_link, container, link_bytes, pick, pick_new_window, task, Spec, ARC};
use crate::actions::{exec::Apartment, jumplist::read::parse_container};

#[test]
fn an_arc_like_packaged_link_gives_its_aumid_and_property_arguments_and_no_path() {
    let _com = Apartment::enter();
    let tasks = parse_container(&container(&[
        link_bytes(&arc_packaged_link()),
        link_bytes(&Spec {
            title: "New tab",
            link_args: Some("--arc-new-tab"),
            ..arc_packaged_link()
        }),
    ]));
    assert_eq!(tasks.len(), 2, "{tasks:?}");
    assert_eq!(tasks[0].title, "New window");
    assert_eq!(tasks[0].args.as_deref(), Some("--arc-new-window"));
    assert_eq!(tasks[0].aumid.as_deref(), Some(ARC));
    assert_eq!(
        tasks[0].path, None,
        "the made-up AppsFolder path is no file"
    );

    // Picked by the AUMID whatever the case and whether or not the app's image is known.
    for (aumid, image) in [
        (ARC, None),
        (
            ARC,
            Some(
                r"C:\Program Files\WindowsApps\TheBrowserCompany.Arc_1_x64__ttt1ap7aakyb4\Arc.exe",
            ),
        ),
        (&*ARC.to_uppercase(), None),
    ] {
        let picked = pick_new_window(&tasks, Some(aumid), image).unwrap();
        assert_eq!(picked.args.as_deref(), Some("--arc-new-window"));
    }
    // Dia's link is another AUMID: not Arc's.
    let dia = link_bytes(&Spec {
        aumid: Some("TheBrowserCompany.Dia_ttt1ap7aakyb4!Dia"),
        path: Some(r"C:\Users\someone\Desktop\TheBrowserCompany.Dia_ttt1ap7aakyb4!Dia"),
        ..arc_packaged_link()
    });
    let dia = parse_container(&container(&[dia]));
    assert_eq!(pick_new_window(&dia, Some(ARC), None), None);
}

#[test]
fn only_a_path_that_ends_in_the_tasks_own_aumid_is_an_apps_folder_path() {
    use crate::actions::jumplist::read::is_apps_folder_path;
    let p = r"C:\Users\x\Desktop\TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc";
    assert!(is_apps_folder_path(p, Some(ARC)));
    assert!(is_apps_folder_path(&p.to_lowercase(), Some(ARC)));
    assert!(!is_apps_folder_path(p, Some("Other!App")));
    assert!(!is_apps_folder_path(p, None));
    assert!(!is_apps_folder_path(
        r"C:\Program Files\Arc\Arc.exe",
        Some(ARC)
    ));
    assert!(!is_apps_folder_path("", Some("")));
}

#[test]
fn the_no_match_report_names_why_each_task_of_the_app_was_rejected() {
    let tasks = [
        task("New tab", None, Some("--arc-new-tab"), Some(ARC)),
        task("New window", Some(r"C:\evil\x.exe"), Some("--a"), Some(ARC)),
        task("Spotify thing", Some(r"C:\s\spotify.exe"), None, None),
    ];
    let report = pick::explain_no_match(&tasks, Some(ARC), None, |_| None);
    assert!(
        report.starts_with("3 tasks read, 2 for this app"),
        "{report}"
    );
    assert!(report.contains("not a new window task"), "{report}");
    assert!(
        report.contains("AUMID matches but its path is not the app's image"),
        "{report}"
    );
    assert!(
        !report.contains("Spotify"),
        "tasks of other apps are only counted: {report}"
    );
}
