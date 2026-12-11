use super::*;
use crate::popup::Event;

#[derive(Debug, PartialEq, Eq)]
struct Fake(&'static str, Option<&'static str>);

impl Tagged for Fake {
    fn tag(&self) -> Option<&'static str> {
        self.1
    }
}

/// A host with fake window handles: (windows, previous).
struct Wins(Vec<isize>, isize);

impl Tagged for Wins {
    fn tag(&self) -> Option<&'static str> {
        None
    }
}

impl Windowed for Wins {
    fn owns(&self, window: isize) -> bool {
        self.0.contains(&window)
    }
    fn previous(&self) -> isize {
        self.1
    }
}

#[test]
fn pressing_a_pinned_popup_while_another_holds_the_foreground_goes_back_to_the_users_window() {
    const APP: isize = 100;
    let mut hosts = Hosts::new();
    // A is engaged (windows 1, 2) and took the foreground from the user's app.
    hosts.pinned.push(Wins(vec![1, 2], APP));
    // B is not engaged yet (windows 3, 4).
    hosts.pinned.push(Wins(vec![3, 4], 0));
    // The press on B finds A in front: B goes back to the user's app, not to A.
    assert_eq!(hosts.user_window(1), Some(APP));
    assert_eq!(hosts.user_window(2), Some(APP), "the input window too");
    // The user's own window in front: that one.
    assert_eq!(hosts.user_window(555), Some(555));
    // Nothing in front, or the popup in front had nothing to go back to: nothing to remember.
    assert_eq!(hosts.user_window(0), None);
    assert_eq!(hosts.user_window(3), None);
    // Never a pinned popup's window, whatever the chain.
    for front in [1, 2, 3, 4, 555] {
        assert!(hosts
            .user_window(front)
            .is_none_or(|w| !hosts.pinned.iter().any(|h| h.owns(w))));
    }
}

fn names(hosts: &Hosts<Fake>) -> (Option<&'static str>, Vec<&'static str>) {
    (
        hosts.active.as_ref().map(|h| h.0),
        hosts.pinned.iter().map(|h| h.0).collect(),
    )
}

#[test]
fn the_active_popup_is_told_by_its_widget() {
    let mut hosts = Hosts::new();
    assert!(!hosts.active_is("question"), "nothing is open");
    hosts.open_active(Fake("other", Some("media")));
    assert!(!hosts.active_is("question"), "another popup is in front");
    hosts.open_active(Fake("question", Some("question")));
    assert!(hosts.active_is("question"));
    // A popup without a widget, and a pinned one of the widget, are not the active one.
    hosts.open_active(Fake("plain", None));
    hosts.pinned.push(Fake("pinned", Some("question")));
    assert!(!hosts.active_is("question"));
}

#[test]
fn a_dismissal_by_widget_takes_only_the_active_popup_of_that_widget() {
    let mut hosts = Hosts::new();
    assert_eq!(hosts.take_active_of("question"), None);
    hosts.open_active(Fake("other", Some("media")));
    assert_eq!(hosts.take_active_of("question"), None);
    assert!(hosts.active.is_some(), "another popup stays");
    hosts.open_active(Fake("question", Some("question")));
    hosts.pinned.push(Fake("pinned", Some("question")));
    assert_eq!(
        hosts.take_active_of("question"),
        Some(Fake("question", Some("question")))
    );
    assert!(hosts.active.is_none());
    assert_eq!(
        hosts.pinned.len(),
        1,
        "a pinned one is left to close_pinned"
    );
}

#[test]
fn the_pin_cycle_open_pin_focus_loss_unpin_outside_click() {
    // Open: a normal popup. A focus loss to another program closes it, an outside press too.
    let mut mode = Mode::Active;
    assert_eq!(mode.on_lost(false), Lost::Close);
    assert_eq!(mode.on_lost(true), Lost::Stay);
    assert!(mode.outside_press_closes() && mode.system_change_closes());
    // Pinned: the foreground is given back, so the popup is not the foreground any more: that is no reason to close.
    mode = mode.pin();
    assert_eq!(mode, Mode::Pinned { engaged: false });
    assert_eq!(mode.on_lost(false), Lost::Stay, "focus loss keeps it");
    assert!(!mode.outside_press_closes() && !mode.system_change_closes());
    // Unpinned: a normal popup again, closed by an outside click.
    mode = mode.unpin();
    assert_eq!(mode, Mode::Active);
    assert!(mode.outside_press_closes());
    assert_eq!(mode.on_lost(false), Lost::Close);
}

#[test]
fn a_click_engages_a_pinned_popup_and_losing_the_foreground_disengages_it_without_closing() {
    let idle = Mode::Pinned { engaged: false };
    assert!(idle.press_engages());
    let held = Mode::Pinned { engaged: true };
    assert!(!held.press_engages(), "once is enough");
    assert!(!Mode::Active.press_engages());
    // Engaged and the user went to another program: let go, stay open.
    assert_eq!(held.on_lost(false), Lost::Disengage);
    // Engaged and still in front: only the capture of a press went (the end of a click or drag).
    assert_eq!(held.on_lost(true), Lost::Stay);
    assert_eq!(idle.on_lost(true), Lost::Stay);
}

#[test]
fn pinning_gives_the_foreground_back_only_when_the_popup_still_holds_it_or_nobody_does() {
    // The window the user had is known and the popup is in front: back to it.
    assert!(should_restore(0x1234, false, false, false, true, false));
    // Nobody is in front (the popup's window went away): back too.
    assert!(should_restore(0x1234, false, false, false, false, true));
    // The user already went to another program (another window took the foreground first): it stays there.
    assert!(!should_restore(0x1234, false, false, false, false, false));
    // There was no window to go back to, or a pick opens another popup at once.
    assert!(!should_restore(0, false, false, false, true, false));
    assert!(!should_restore(0x1234, true, false, false, true, false));
}

#[test]
fn a_close_because_the_user_went_elsewhere_never_gives_the_foreground_back() {
    // A press on another monitor's window (Discord) while the panel, opened over a game, still holds the foreground: the
    // press is seen before Discord takes it, so the panel is "in front" or nobody is, and the game must not come back.
    for (ours, nobody) in [(true, false), (false, true), (true, true), (false, false)] {
        assert!(
            !should_restore(0x1234, false, false, true, ours, nobody),
            "ours {ours}, nobody in front {nobody}"
        );
    }
    // Esc over the game (no one went elsewhere, nobody else took the foreground): back to the game.
    assert!(should_restore(0x1234, false, false, false, true, false));
}

#[test]
fn a_pick_that_hands_the_foreground_to_a_tray_app_is_never_given_back_to_the_window_before() {
    // The right-click bug: the popover closed and gave the foreground back while the app was about to take it for its menu.
    for (ours, nobody) in [(true, false), (false, true), (true, true), (false, false)] {
        assert!(
            !should_restore(0x1234, false, true, false, ours, nobody),
            "ours {ours}, nobody in front {nobody}"
        );
    }
    // The same close without the hand-over still restores.
    assert!(should_restore(0x1234, false, false, false, true, false));
}

#[test]
fn opening_a_popup_displaces_the_active_one_and_keeps_every_pinned_one() {
    let mut hosts = Hosts::new();
    assert_eq!(hosts.open_active(Fake("calendar", Some("calendar"))), None);
    assert!(hosts.pin_active());
    assert!(!hosts.pin_active(), "nothing active to pin");
    assert_eq!(hosts.open_active(Fake("volume", Some("volume"))), None);
    assert!(hosts.pin_active());
    // A menu opens: both stay.
    assert_eq!(hosts.open_active(Fake("menu", None)), None);
    assert_eq!(names(&hosts), (Some("menu"), vec!["calendar", "volume"]));
    // Another menu displaces the first menu only.
    assert_eq!(
        hosts.open_active(Fake("menu 2", None)),
        Some(Fake("menu", None))
    );
    assert_eq!(names(&hosts), (Some("menu 2"), vec!["calendar", "volume"]));
}

#[test]
fn asking_for_a_pinned_widget_again_takes_it_out_to_close_it() {
    let mut hosts = Hosts::new();
    assert!(hosts
        .add_pinned(Fake("calendar", Some("calendar")))
        .is_none());
    assert!(hosts.add_pinned(Fake("volume", Some("volume"))).is_none());
    assert!(hosts.has_pinned("volume"));
    assert_eq!(
        hosts.take_pinned("volume"),
        Some(Fake("volume", Some("volume")))
    );
    assert!(!hosts.has_pinned("volume"));
    assert_eq!(
        hosts.take_pinned("volume"),
        None,
        "not pinned any more: it opens normally"
    );
    assert_eq!(names(&hosts), (None, vec!["calendar"]));
}

#[test]
fn a_widget_is_pinned_once() {
    let mut hosts = Hosts::new();
    assert_eq!(hosts.add_pinned(Fake("a", Some("battery"))), None);
    assert_eq!(
        hosts.add_pinned(Fake("b", Some("battery"))),
        Some(Fake("b", Some("battery")))
    );
    assert_eq!(hosts.add_pinned(Fake("c", None)), None);
    assert_eq!(hosts.add_pinned(Fake("d", None)), None);
    assert_eq!(hosts.pinned.len(), 3);
}

#[test]
fn unpinning_makes_the_popup_the_active_one_and_displaces_what_was_active() {
    let mut hosts = Hosts::new();
    assert!(hosts
        .add_pinned(Fake("calendar", Some("calendar")))
        .is_none());
    assert!(hosts.add_pinned(Fake("volume", Some("volume"))).is_none());
    assert_eq!(hosts.unpin(5), None, "no such popup");
    assert_eq!(hosts.unpin(0), None);
    assert_eq!(names(&hosts), (Some("calendar"), vec!["volume"]));
    assert_eq!(hosts.unpin(0), Some(Fake("calendar", Some("calendar"))));
    assert_eq!(names(&hosts), (Some("volume"), vec![]));
}

fn devices(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

#[test]
fn a_pinned_popup_is_hidden_with_a_fullscreen_app_and_closed_with_its_monitor() {
    let present = devices(&["A", "B"]);
    let full = devices(&["B"]);
    assert_eq!(
        fate(Some("A"), &present, &full, false),
        Fate::Keep { hidden: false }
    );
    assert_eq!(
        fate(Some("B"), &present, &full, false),
        Fate::Keep { hidden: true }
    );
    assert_eq!(fate(Some("C"), &present, &full, false), Fate::Close);
    assert_eq!(fate(None, &present, &full, false), Fate::Close);
}

#[test]
fn the_hover_preview_closes_instead_of_hiding_so_the_dock_lets_go_of_it() {
    let present = devices(&["A", "B"]);
    let full = devices(&["B"]);
    assert_eq!(fate(Some("B"), &present, &full, true), Fate::Close);
    // On a monitor without a fullscreen app it stays.
    assert_eq!(
        fate(Some("A"), &present, &full, true),
        Fate::Keep { hidden: false }
    );
}

#[test]
fn a_popup_that_does_not_hold_the_mouse_takes_no_capture_at_rest() {
    // The launcher's panel: active, no capture at open, so the bars hear the cursor while it is open.
    assert!(!Mode::Active.captures_at_open(false));
    // A menu or a popover holds it all its life, as it always did; a pinned popup never does.
    assert!(Mode::Active.captures_at_open(true));
    assert!(!Mode::Pinned { engaged: false }.captures_at_open(true));
    assert!(!Mode::Pinned { engaged: true }.captures_at_open(true));
}

#[test]
fn a_press_inside_a_popup_without_the_mouse_holds_it_until_the_button_goes_up() {
    assert!(Mode::Active.press_captures(false), "a drag goes on outside");
    assert!(
        !Mode::Active.press_captures(true),
        "it holds the capture already"
    );
    assert!(Mode::Pinned { engaged: false }.press_captures(true));
    assert!(Mode::Pinned { engaged: true }.press_captures(true));
}

#[test]
fn the_wheel_over_a_bar_is_not_heard_by_a_popup_without_the_mouse() {
    // Without the mouse, the panel hears the wheel over its own glass and nothing over a bar.
    assert!(Mode::Active.hears_wheel(false, true));
    assert!(!Mode::Active.hears_wheel(false, false));
    // Every other popup hears it as ever.
    assert!(Mode::Active.hears_wheel(true, false));
    assert!(Mode::Pinned { engaged: false }.hears_wheel(true, false));
}

#[test]
fn the_wheel_is_dropped_only_by_an_active_popup_without_the_mouse_away_from_its_glass() {
    // Every case of the arm of `Host::handle` that answers `Stay` for the wheel (`!hears_wheel`).
    let modes = [
        Mode::Active,
        Mode::Pinned { engaged: false },
        Mode::Pinned { engaged: true },
    ];
    for mode in modes {
        for holds in [false, true] {
            for over_glass in [false, true] {
                let dropped = !mode.hears_wheel(holds, over_glass);
                assert_eq!(
                    dropped,
                    mode == Mode::Active && !holds && !over_glass,
                    "{mode:?}, holds the mouse {holds}, over the glass {over_glass}"
                );
            }
        }
    }
}

const DOWN: Event = Event::MouseDown {
    x: 1,
    y: 1,
    primary: true,
};
const UP: Event = Event::MouseUp {
    x: 1,
    y: 1,
    primary: false,
};

#[test]
fn only_a_popup_without_the_mouse_takes_the_capture_for_a_press() {
    // What `event_for_content` leaves to `hold_for_press`: an active popup that holds the mouse has the capture already.
    assert_eq!(Mode::Active.hold(true, DOWN, || false), Hold::Keep);
    assert_eq!(Mode::Active.hold(false, DOWN, || false), Hold::Take);
    assert_eq!(
        Mode::Pinned { engaged: false }.hold(true, DOWN, || false),
        Hold::Take
    );
    // The middle button is a press too.
    assert_eq!(
        Mode::Active.hold(false, Event::MiddleDown { x: 1, y: 1 }, || false),
        Hold::Take
    );
    // A popup that holds the mouse never lets go of it for a button-up.
    assert_eq!(Mode::Active.hold(true, UP, || false), Hold::Keep);
}

#[test]
fn the_capture_goes_with_the_last_button_and_not_before() {
    assert_eq!(Mode::Active.hold(false, UP, || false), Hold::Release);
    assert_eq!(
        Mode::Active.hold(false, UP, || true),
        Hold::Keep,
        "the other button still holds the drag"
    );
    assert_eq!(
        Mode::Pinned { engaged: true }.hold(true, UP, || true),
        Hold::Keep
    );
    // Not asked for anything but a release.
    let ask = || -> bool { panic!("only a release asks") };
    assert_eq!(Mode::Active.hold(false, DOWN, ask), Hold::Take);
    assert_eq!(
        Mode::Active.hold(false, Event::MouseMove { x: 0, y: 0 }, ask),
        Hold::Keep
    );
    assert_eq!(Mode::Active.hold(false, Event::Timer, ask), Hold::Keep);
}

#[test]
fn a_press_on_a_bar_closes_only_an_active_popup_that_does_not_hold_the_mouse() {
    assert!(press_on_bar_closes(Some(false)), "the launcher's panel");
    assert!(
        !press_on_bar_closes(Some(true)),
        "a menu's capture delivers its own outside press"
    );
    assert!(
        !press_on_bar_closes(None),
        "nothing open: the click is the bar's own"
    );
}

#[test]
fn the_panel_keeps_the_keyboard_while_the_cursor_is_over_the_bars() {
    // The bars never activate (`MA_NOACTIVATE`) and the panel loses nothing by being hovered past: only a loss of the
    // activation closes it, and only when the foreground is not one of its own windows.
    assert_eq!(Mode::Active.on_lost(true), Lost::Stay);
    // A click on another program takes the foreground away: the panel closes (what ends it without a capture).
    assert_eq!(Mode::Active.on_lost(false), Lost::Close);
}
