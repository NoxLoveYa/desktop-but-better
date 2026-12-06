use super::*;
use crate::apps::{launch::Target, AppId, AppInfo};

fn item(target: Target, app: Option<AppInfo>) -> Item {
    Item {
        key: "k".into(),
        target: Some(target),
        app,
        pinned: true,
        start: false,
        name: "App".into(),
    }
}

fn not_running() -> Item {
    item(Target::from_path("c:\\a.exe"), None)
}

fn click_of(i: &Item, button: Button, shift: bool, ctrl: bool) -> ClickAction {
    action_of(i, button, shift, ctrl, MultiWindowClick::List)
}

#[test]
fn a_plain_left_click_on_an_app_that_is_not_running_starts_it() {
    assert_eq!(
        click_of(&not_running(), Button::Left, false, false),
        ClickAction::Launch
    );
}

#[test]
fn middle_click_shift_click_and_ctrl_click_start_a_new_instance_of_an_app_that_is_not_running() {
    let i = not_running();
    assert_eq!(
        click_of(&i, Button::Middle, false, false),
        ClickAction::Launch
    );
    assert_eq!(click_of(&i, Button::Left, true, false), ClickAction::Launch);
    assert_eq!(
        click_of(&i, Button::Middle, true, true),
        ClickAction::Launch
    );
    assert_eq!(click_of(&i, Button::Left, false, true), ClickAction::Launch);
}

#[test]
fn ctrl_shift_click_runs_a_target_with_a_path_as_administrator() {
    assert_eq!(
        click_of(&not_running(), Button::Left, true, true),
        ClickAction::LaunchElevated
    );
}

#[test]
fn ctrl_shift_click_on_a_target_without_a_path_does_nothing() {
    let by_aumid = item(Target::from_aumid("Vendor.App"), None);
    assert_eq!(
        click_of(&by_aumid, Button::Left, true, true),
        ClickAction::Ignore
    );
    // The same item with a path: elevated.
    let with_path = item(
        Target {
            aumid: Some("Vendor.App".into()),
            path: Some("c:\\app.exe".into()),
            args: None,
        },
        None,
    );
    assert_eq!(
        click_of(&with_path, Button::Left, true, true),
        ClickAction::LaunchElevated
    );
}

#[test]
fn an_item_without_a_target_has_no_path_for_the_elevated_start() {
    let mut i = not_running();
    i.target = None;
    assert_eq!(click_of(&i, Button::Left, true, true), ClickAction::Ignore);
}

#[test]
fn a_click_while_the_app_starts_is_ignored_but_a_new_instance_is_not() {
    let starting = AppInfo {
        id: AppId::Path("c:\\a.exe".into()),
        windows: Vec::new(),
        foreground: false,
        attention: false,
        starting: true,
    };
    let i = item(Target::from_path("c:\\a.exe"), Some(starting));
    assert_eq!(
        click_of(&i, Button::Left, false, false),
        ClickAction::Ignore
    );
    assert_eq!(click_of(&i, Button::Left, false, true), ClickAction::Ignore);
    assert_eq!(
        click_of(&i, Button::Middle, false, false),
        ClickAction::Launch
    );
    assert_eq!(click_of(&i, Button::Left, true, false), ClickAction::Launch);
}

#[test]
fn the_window_mode_of_the_settings_reaches_the_table() {
    // No window is alive here, so both modes start the app; the point is that the mode is passed on and not dropped.
    for mode in [MultiWindowClick::List, MultiWindowClick::Recent] {
        assert_eq!(
            action_of(&not_running(), Button::Left, false, false, mode),
            ClickAction::Launch
        );
    }
}
