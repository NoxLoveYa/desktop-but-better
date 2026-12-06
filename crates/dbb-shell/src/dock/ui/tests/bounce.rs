//! `dock.bounce`: an app that turns `starting` bounces only while the key is on.

use super::*;
use crate::apps::AppInfo;

/// A shared state with one app that was launched and has no window yet.
fn starting_shared(bounce: bool) -> Shared {
    let mut sh = shared(&[]);
    sh.settings.bounce = bounce;
    sh.apps = vec![AppInfo {
        id: AppId::from_path("c:\\launching.exe").unwrap(),
        windows: Vec::new(),
        foreground: false,
        attention: false,
        starting: true,
    }];
    sh.rebuild();
    sh
}

#[test]
fn a_starting_app_bounces_while_the_key_is_on() {
    let v = view_with_items(&starting_shared(true));
    assert_eq!(v.bouncing.len(), 1);
}

#[test]
fn with_the_key_off_the_starting_app_still_shows_its_icon_but_does_not_bounce() {
    let v = view_with_items(&starting_shared(false));
    assert!(v.bouncing.is_empty());
    // The starting state itself (and its indicator) is the same.
    assert!(v.slots[0].item().unwrap().starting());
}

#[test]
fn turning_the_key_off_does_not_stop_a_bounce_that_runs() {
    let mut v = view_with_items(&starting_shared(true));
    let off = starting_shared(false);
    // The same items, the key now off: nothing changes for the app that is bouncing.
    assert!(!v.sync_items(&off));
    assert_eq!(v.bouncing.len(), 1);
}

#[test]
fn the_default_is_a_bounce() {
    assert!(Dock::default().bounce);
}
