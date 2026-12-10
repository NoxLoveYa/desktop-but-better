use std::sync::Arc;

use dbb_launcher::catalog::Entry;
use dbb_win::apps_folder::{AppEntry, AppsEvent};

use super::*;
use crate::bar::Rect;
use crate::launcher::catalog::fold_text;
use crate::launcher::sources::Msg;
use crate::launcher::testutil::{enabled, FakeWinEnv, Harness};

fn app_entry(id: &str, name: &str, program: Option<&str>) -> Entry {
    Entry {
        key: format!("app:{id}"),
        kind: Kind::App,
        name: name.into(),
        folded: fold_text(name),
        keywords: Vec::new(),
        detail: String::new(),
        launch: Target::AppsFolder(id.into()),
        admin_path: program.map(Into::into),
    }
}

fn catalog(entries: Vec<Entry>) -> Catalog {
    Catalog { entries }
}

fn aumid(id: &str) -> AppId {
    AppId::from_aumid(id).unwrap()
}

fn path(p: &str) -> AppId {
    AppId::from_path(p).unwrap()
}

fn monitor(device: &str, left: i32, top: i32) -> MonitorDesc {
    MonitorDesc {
        device: device.into(),
        handle: 1,
        rect: Rect {
            left,
            top,
            right: left + 1920,
            bottom: top + 1080,
        },
        dpi: 96,
        refresh_hz: 60,
        primary: left == 0 && top == 0,
    }
}

fn entry(hwnd: Hwnd, app: AppId, title: &str, monitor: &str) -> SwitchEntry {
    SwitchEntry {
        hwnd,
        app,
        title: title.into(),
        monitor: monitor.into(),
        minimized: false,
    }
}

#[test]
fn a_window_links_to_the_app_that_starts_as_its_identity() {
    let links = Links::new(&catalog(vec![
        app_entry(
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            "Calculator",
            None,
        ),
        app_entry(
            "{1AC14E77}\\Google\\Chrome\\chrome.exe",
            "Google Chrome",
            Some(r"C:\Program Files\Google\Chrome\chrome.exe"),
        ),
    ]));
    assert_eq!(
        links.key_for(&aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), "x"),
        Some("app:Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into()),
        "by AUMID, whatever the case"
    );
    assert_eq!(
        links.key_for(&path(r"c:\program files\google\chrome\chrome.exe"), "x"),
        Some("app:{1AC14E77}\\Google\\Chrome\\chrome.exe".into()),
        "by the program file"
    );
    assert_eq!(links.key_for(&path(r"C:\other\thing.exe"), "Thing"), None);
}

#[test]
fn a_launcher_stub_links_by_the_one_app_of_the_same_name() {
    // Discord's shortcut starts `Update.exe`; its window is `app-1.0.9\Discord.exe` (a Squirrel app).
    let links = Links::new(&catalog(vec![
        app_entry(
            "id.discord",
            "Discord",
            Some(r"C:\Users\me\AppData\Local\Discord\Update.exe"),
        ),
        app_entry("id.other", "Other", Some(r"C:\Other\other.exe")),
    ]));
    let window = path(r"C:\Users\me\AppData\Local\Discord\app-1.0.9\Discord.exe");
    assert_eq!(
        links.key_for(&window, "Discord"),
        Some("app:id.discord".into())
    );
    assert_eq!(
        links.key_for(&window, "DISCORD"),
        Some("app:id.discord".into()),
        "folded compare"
    );
    assert_eq!(links.key_for(&window, "Discord Canary"), None);
}

#[test]
fn two_apps_of_one_name_link_nothing_by_name() {
    let links = Links::new(&catalog(vec![
        app_entry("id.a", "Terminal", Some(r"C:\A\a.exe")),
        app_entry("id.b", "Terminal", Some(r"C:\B\b.exe")),
    ]));
    assert_eq!(links.key_for(&path(r"C:\C\c.exe"), "Terminal"), None);
    assert_eq!(
        links.key_for(&path(r"C:\A\a.exe"), "Terminal"),
        Some("app:id.a".into()),
        "the identity still links"
    );
}

#[test]
fn monitors_are_numbered_left_to_right_and_only_when_there_are_several() {
    let places = place_names(&[
        monitor("\\\\.\\DISPLAY2", 1920, 0),
        monitor("\\\\.\\DISPLAY1", 0, 0),
        monitor("\\\\.\\DISPLAY3", 1920, -1080),
    ]);
    assert_eq!(places["\\\\.\\DISPLAY1"], "Monitor 1");
    assert_eq!(
        places["\\\\.\\DISPLAY3"], "Monitor 2",
        "a tie goes top first"
    );
    assert_eq!(places["\\\\.\\DISPLAY2"], "Monitor 3");
    assert!(place_names(&[monitor("A", 0, 0)]).is_empty());
    assert!(place_names(&[]).is_empty());
}

#[test]
fn the_list_follows_the_models_order_with_titles_places_and_elevation() {
    let calc = aumid("calc!app");
    let notes = path(r"C:\n\notes.exe");
    let links = Links::new(&catalog(vec![app_entry("calc!app", "Calculator", None)]));
    let mut env = FakeWinEnv::default();
    env.names.insert(calc.clone(), "Calculator".into());
    env.names.insert(notes.clone(), "Notes".into());
    env.elevated.insert(30);
    let mut minimized = entry(20, notes.clone(), "  todo  ", "B");
    minimized.minimized = true;
    let list = build(
        &[
            entry(30, calc.clone(), "Calculator", "A"),
            minimized,
            entry(10, notes, "", "Z"),
        ],
        &place_names(&[monitor("A", 0, 0), monitor("B", 1920, 0)]),
        &links,
        &mut env,
    );
    let rows: Vec<_> = list
        .iter()
        .map(|w| {
            (
                w.hwnd,
                w.title.as_str(),
                w.app.as_str(),
                w.place.as_str(),
                w.minimized,
                w.elevated,
                w.app_key.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                30,
                "Calculator",
                "Calculator",
                "Monitor 1",
                false,
                true,
                Some("app:calc!app")
            ),
            (20, "todo", "Notes", "Monitor 2", true, false, None),
            (10, "Notes", "Notes", "", false, false, None),
        ],
        "an empty title shows the app name, an unknown monitor no place"
    );
    assert!(list.iter().all(|w| w.icon.is_some()));
}

#[test]
fn the_launcher_builds_the_list_only_while_windows_are_on() {
    let apps = [AppEntry {
        id: "id.notes".into(),
        name: "Notes".into(),
        target: Some(r"C:\n\notes.exe".into()),
    }];
    let mut h = Harness::new(&enabled());
    h.launcher.ui_ready();
    let epoch = h.launcher.apps_epoch;
    h.launcher.mail.push(Msg::Apps {
        epoch,
        event: AppsEvent::List(Arc::new(apps.to_vec())),
    });
    h.launcher.on_data();
    let entries = [entry(5, path(r"C:\n\notes.exe"), "todo", "A")];
    let mut env = FakeWinEnv::default();
    let list = h.launcher.window_items(&entries, &[], &mut env);
    assert_eq!(list.len(), 1);
    assert_eq!(
        list[0].app_key.as_deref(),
        Some("app:id.notes"),
        "linked through the catalog the launcher built"
    );
    let mut off = enabled();
    off.launcher.windows = false;
    h.launcher.apply_settings(&off);
    assert!(h.launcher.window_items(&entries, &[], &mut env).is_empty());
    assert!(!h.launcher.facts().windows);
}

#[test]
fn a_burst_of_model_changes_is_one_feed_one_gap_after_the_first() {
    let mut h = Harness::new(&enabled());
    let t0 = Instant::now();
    assert_eq!(h.launcher.feed_deadline(), None);
    h.launcher.feed_later(t0);
    h.launcher.feed_later(t0 + FEED_GAP / 2);
    h.launcher
        .feed_later(t0 + FEED_GAP - Duration::from_millis(1));
    assert_eq!(
        h.launcher.feed_deadline(),
        Some(t0 + FEED_GAP),
        "the later changes wait for the first one's turn"
    );
    assert!(!h
        .launcher
        .take_feed_due(t0 + FEED_GAP - Duration::from_millis(1)));
    assert!(h.launcher.take_feed_due(t0 + FEED_GAP));
    assert!(!h.launcher.take_feed_due(t0 + FEED_GAP * 2), "once");
    assert_eq!(h.launcher.feed_deadline(), None);
    h.launcher.feed_later(t0 + FEED_GAP * 3);
    assert_eq!(
        h.launcher.feed_deadline(),
        Some(t0 + FEED_GAP * 4),
        "the next burst"
    );
}

#[test]
fn the_launcher_deadline_is_the_feed_when_nothing_else_waits_and_a_feed_now_serves_it() {
    let mut h = Harness::new(&enabled());
    let t0 = Instant::now();
    assert_eq!(h.launcher.deadline(), None);
    h.launcher.feed_later(t0);
    assert_eq!(h.launcher.deadline(), Some(t0 + FEED_GAP));
    h.launcher.feed(&[], &[], &mut FakeWinEnv::default());
    assert_eq!(h.launcher.deadline(), None, "fed by hand: nothing waits");
    h.launcher.feed_later(t0);
    h.launcher.panel_closed();
    assert_eq!(
        h.launcher.deadline(),
        None,
        "a closed panel drops the waiting feed"
    );
}
