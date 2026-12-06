//! The hover preview as the dock's views see it: the label rule and what the setting and the probe allow.

use super::*;
use crate::apps::AppInfo;
use crate::apps::WindowInfo;
use crate::dock::hover_preview::{Action, Icon};

fn hash_of(v: &View, slot: usize) -> u64 {
    v.slots[slot].item().unwrap().hash()
}

#[test]
fn the_label_hides_only_for_the_icon_whose_preview_is_open() {
    let sh = shared(&["c:\\a.exe", "c:\\b.exe"]);
    let mut v = view_with_items(&sh);
    let (a, b) = (hash_of(&v, 0), hash_of(&v, 1));
    assert!(
        v.label_allowed_for(a) && v.label_allowed_for(b),
        "no preview"
    );
    v.preview_hash = Some(a);
    assert!(!v.label_allowed_for(a), "the preview has the titles");
    assert!(v.label_allowed_for(b), "another icon keeps its label");
    v.preview_hash = None;
    assert!(v.label_allowed_for(a), "the label is back once it closed");
}

#[test]
fn with_the_setting_off_no_icon_offers_a_preview_and_nothing_is_armed() {
    let mut sh = shared(&["c:\\a.exe"]);
    let mut v = view_with_items(&sh);
    v.settings.hover_previews = false;
    assert_eq!(v.preview_target(0), None);
    v.preview_hover(&mut sh, Some(0));
    assert_eq!(sh.preview.machine.deadline(), None, "no timer at rest");
    assert_eq!(v.preview_hash, None);
}

#[test]
fn an_icon_without_a_live_window_offers_no_preview() {
    // A pinned app that is not running: only the name label, as before.
    let mut sh = shared(&["c:\\a.exe"]);
    let mut v = view_with_items(&sh);
    assert!(v.settings.hover_previews, "on by default");
    assert_eq!(v.preview_target(0), None);
    v.preview_hover(&mut sh, Some(0));
    assert_eq!(sh.preview.machine.deadline(), None);

    // A running app whose only window is gone (a stale handle) is the same.
    let mut sh = shared(&[]);
    sh.apps = vec![AppInfo {
        id: AppId::from_path("c:\\gone.exe").unwrap(),
        windows: vec![WindowInfo {
            hwnd: 0,
            title: String::new(),
            monitor: String::new(),
            minimized: false,
            attention: false,
            foreground: false,
            opened: 1,
        }],
        foreground: false,
        attention: false,
        starting: false,
    }];
    sh.rebuild();
    let v = view_with_items(&sh);
    assert_eq!(v.preview_target(0), None);
}

#[test]
fn closing_with_nothing_open_does_nothing() {
    let mut sh = shared(&["c:\\a.exe"]);
    sh.preview.close();
    assert!(!sh.preview.machine.is_open());
    assert_eq!(sh.preview.machine.deadline(), None);
}

#[test]
fn the_machine_of_the_shared_state_opens_and_closes_through_its_actions() {
    let mut sh = shared(&[]);
    let icon = Icon { bar: 1, hash: 5 };
    let now = std::time::Instant::now();
    sh.preview.machine.hover(now, Some(icon));
    let due = sh.preview.machine.deadline().expect("armed while it waits");
    assert_eq!(sh.preview.machine.timer(due), Some(Action::Open(icon)));
    // A click: the preview is over at once, and nothing stays armed.
    sh.preview.close();
    assert!(!sh.preview.machine.is_open());
    assert_eq!(sh.preview.machine.deadline(), None);
}
