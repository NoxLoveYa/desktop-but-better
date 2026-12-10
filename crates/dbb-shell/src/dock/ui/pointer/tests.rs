use super::*;
use crate::apps::{launch::Target, AppId, AppInfo};
use crate::dock::items::Special;

fn item(target: Target, app: Option<AppInfo>) -> Item {
    Item {
        key: "k".into(),
        target: Some(target),
        app,
        pinned: true,
        special: Special::None,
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

fn apply(s: &mut input::State, kind: input::Kind, under: Option<usize>) -> Vec<input::Effect> {
    let mut out = Vec::new();
    s.apply(input::Mouse::new(kind, 0.0, 0.0), under, &mut out);
    out
}

fn is_click(e: &input::Effect, item: usize) -> bool {
    matches!(e, input::Effect::Click { item: i, button: Button::Left, .. } if *i == item)
}

#[test]
fn the_dock_clicks_on_the_button_up_in_the_same_turn_with_no_wait_for_a_second_click() {
    let mut s = input::State::default();
    apply(&mut s, input::Kind::Move, Some(2));
    // The press alone does nothing yet: no early click, and nothing is left waiting after the release.
    assert!(!apply(&mut s, input::Kind::LeftDown, Some(2))
        .iter()
        .any(|e| is_click(e, 2)));
    let up = apply(&mut s, input::Kind::LeftUp, Some(2));
    assert!(up.iter().any(|e| is_click(e, 2)), "{up:?}");
    // A release with no press (the second half of a stale double click) clicks nothing.
    assert!(apply(&mut s, input::Kind::LeftUp, Some(2)).is_empty());
}

#[test]
fn two_quick_clicks_on_one_icon_are_two_clicks_not_one_double_click() {
    let mut s = input::State::default();
    apply(&mut s, input::Kind::Move, Some(1));
    let mut clicks = 0;
    for _ in 0..2 {
        apply(&mut s, input::Kind::LeftDown, Some(1));
        clicks += apply(&mut s, input::Kind::LeftUp, Some(1))
            .iter()
            .filter(|e| is_click(e, 1))
            .count();
    }
    assert_eq!(clicks, 2);
    // The input windows have no `CS_DBLCLKS`: a second press arrives as `WM_LBUTTONDOWN`. A double-click message would
    // be dropped by the decoder, so it must never be asked for.
    assert!(input::decode(0x0203, 0).is_none());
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
