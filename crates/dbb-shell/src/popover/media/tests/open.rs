//! "Open <app>": the dock's left click on the app without its minimise, and the foreground it leaves to the app.

use dbb_config::MultiWindowClick;

use super::*;
use crate::apps::click::{decide, Button, ClickAction, ClickInput, LiveWindow};
use crate::popover::media::model::open_action;
use crate::popover::VK_TAB;

fn window(hwnd: isize, minimized: bool) -> LiveWindow {
    LiveWindow { hwnd, minimized }
}

/// What `ClickInput::read` gives for a plain left click on an app with `windows` (most recent first), `front` in front.
fn input(windows: Vec<LiveWindow>, front: Option<isize>, starting: bool) -> ClickInput {
    ClickInput {
        button: Button::Left,
        shift: false,
        ctrl: false,
        opened: windows.iter().map(|w| w.hwnd).collect(),
        windows,
        front,
        starting,
        has_path: true,
        mode: MultiWindowClick::Recent,
    }
}

#[test]
fn an_app_already_in_front_is_left_alone() {
    let i = input(vec![window(5, false)], Some(5), false);
    assert!(
        matches!(decide(&i), ClickAction::Minimize(5)),
        "the dock would minimise it"
    );
    assert_eq!(open_action(&i), ClickAction::Ignore);
}

#[test]
fn several_windows_with_one_in_front_are_not_all_minimised() {
    let i = input(vec![window(5, false), window(6, false)], Some(5), false);
    assert!(matches!(decide(&i), ClickAction::MinimizeAll(_)));
    assert_eq!(open_action(&i), ClickAction::Ignore);
}

#[test]
fn an_app_behind_another_window_is_activated() {
    let i = input(vec![window(5, false)], None, false);
    assert_eq!(
        open_action(&i),
        ClickAction::Activate {
            hwnd: 5,
            restore: false
        }
    );
}

#[test]
fn a_minimised_app_is_restored() {
    let i = input(vec![window(5, true)], None, false);
    assert_eq!(
        open_action(&i),
        ClickAction::Activate {
            hwnd: 5,
            restore: true
        }
    );
}

#[test]
fn the_most_recent_window_is_activated_when_none_of_several_is_in_front() {
    let i = input(vec![window(6, false), window(5, true)], None, false);
    assert_eq!(
        open_action(&i),
        ClickAction::Activate {
            hwnd: 6,
            restore: false
        }
    );
}

#[test]
fn an_app_without_a_window_gets_the_docks_launch() {
    // Running but hidden in the tray: the model has no window of it, as for a dock icon of a pin with none.
    let i = input(vec![], None, false);
    assert_eq!(open_action(&i), decide(&i));
    assert_eq!(open_action(&i), ClickAction::Launch);
    // A launch under way is not started twice.
    let starting = input(vec![], None, true);
    assert_eq!(open_action(&starting), ClickAction::Ignore);
}

#[test]
fn an_app_that_does_not_run_is_launched() {
    // `Source::running` is `None`: the model has no app, the dock's input is empty.
    let i = ClickInput::read(
        None,
        Button::Left,
        false,
        false,
        false,
        MultiWindowClick::Recent,
    );
    assert_eq!(open_action(&i), ClickAction::Launch);
}

#[test]
fn the_popover_gives_the_foreground_away_after_an_open_and_only_then() {
    let mut m = playing_alone();
    assert!(!m.gives_foreground(), "nothing was pressed");
    let open = m.layout.open;
    assert!(click(&mut m, open).close);
    assert!(
        m.gives_foreground(),
        "the raised app keeps the foreground, the host does not restore the user's window"
    );
    // A pinned popover stays open: the next event is not an open.
    key(&mut m, VK_TAB);
    assert!(!m.gives_foreground());
    let mut other = playing_alone();
    let play = other.layout.play;
    click(&mut other, play);
    assert!(
        !other.gives_foreground(),
        "a transport button gives nothing"
    );
}

#[test]
fn an_open_with_nothing_to_do_gives_the_user_their_window_back() {
    set_opened(false);
    let mut m = playing_alone();
    let open = m.layout.open;
    assert!(click(&mut m, open).close, "the popover still closes");
    assert!(!m.gives_foreground(), "nothing was raised or started");
    set_opened(true);
}

#[test]
fn the_flag_is_only_of_one_close() {
    // A pinned popover: the pin calls `kept_open` instead of closing.
    let mut m = playing_alone();
    let open = m.layout.open;
    click(&mut m, open);
    assert!(m.gives_foreground());
    Pinnable::kept_open(&mut m);
    assert!(!m.gives_foreground());
    // A close ends it as well.
    click(&mut m, open);
    assert!(m.gives_foreground());
    m.closed(CloseReason::Dismissed);
    assert!(!m.gives_foreground());
}
