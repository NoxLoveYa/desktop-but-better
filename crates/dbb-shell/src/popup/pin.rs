//! Pinned popups, the pure part (docs/shell-design.md 4.1 "Menu, popover"): what mode a popup is in and how it reacts to
//! losing the foreground or an outside press, where the foreground goes back to, and the list of hosts (one active popup
//! and any number of pinned ones). No window is touched here, so the rules are unit-tested.

/// How a popup holds the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The one open popup: it has the foreground and the mouse capture, and an outside click, a focus loss or a display
    /// change closes it.
    Active,
    /// Pinned: it stays. It holds neither the foreground nor the capture (it never activates), unless the user clicked it:
    /// `engaged` is the time it holds the foreground to get the keyboard, like a menu.
    Pinned { engaged: bool },
}

/// What a pinned or active popup does when activation, focus or the mouse capture was lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    /// The popup is over.
    Close,
    /// A pinned popup that held the foreground lets it go; it stays open and stops being activatable.
    Disengage,
    /// Nothing ends; a press or a drag in progress will not get its button-up.
    Stay,
}

impl Mode {
    pub fn is_pinned(self) -> bool {
        matches!(self, Mode::Pinned { .. })
    }

    /// The pinned state of an active popup: the foreground goes back (`should_restore`), nothing is held.
    pub fn pin(self) -> Mode {
        Mode::Pinned { engaged: false }
    }

    /// A pinned popup that is made a normal one again.
    pub fn unpin(self) -> Mode {
        Mode::Active
    }

    /// `foreground_is_ours`: one of the popup's own windows is the foreground window.
    pub fn on_lost(self, foreground_is_ours: bool) -> Lost {
        match self {
            Mode::Active if foreground_is_ours => Lost::Stay,
            Mode::Active => Lost::Close,
            Mode::Pinned { engaged: true } if !foreground_is_ours => Lost::Disengage,
            Mode::Pinned { .. } => Lost::Stay,
        }
    }

    /// A press outside the glass closes an active popup (its capture delivers it); a pinned one has no capture.
    pub fn outside_press_closes(self) -> bool {
        !self.is_pinned()
    }

    /// A display, DPI or work-area change closes an active popup; the app re-lays a pinned one out.
    pub fn system_change_closes(self) -> bool {
        !self.is_pinned()
    }

    /// A press on a pinned popup that does not hold the foreground makes it take it (the user is interacting).
    pub fn press_engages(self) -> bool {
        self == Mode::Pinned { engaged: false }
    }
}

/// Whether a closing or pinning popup gives the foreground back to the window the user had (`previous`): not when a pick
/// opens another popup at once (`handed_over`), and only when nobody else took the foreground since (a click on another
/// program is the user's choice and stays).
///
/// Never when the pick gave the foreground to the program it acts on (`to_app`: a click on a tray icon, whose app opens its
/// menu from a message posted in the same turn and takes the foreground for it): the restore would run between the grant and
/// the app's `SetForegroundWindow`, or after it, and the menu opens behind the user's window or closes at once because its
/// owner lost the activation.
pub fn should_restore(
    previous: isize,
    handed_over: bool,
    to_app: bool,
    foreground_is_ours: bool,
    nobody_in_front: bool,
) -> bool {
    previous != 0 && !handed_over && !to_app && (foreground_is_ours || nobody_in_front)
}

/// What names a host in the list: the pin id of its content (the widget it shows).
pub trait Tagged {
    fn tag(&self) -> Option<&'static str>;
}

/// What the list needs of a host to tell whose window the foreground is.
pub trait Windowed {
    /// One of the popup's windows is `window`.
    fn owns(&self, window: isize) -> bool;
    /// The window the popup took the foreground from (0: none).
    fn previous(&self) -> isize;
}

/// The popups of the thread: at most one active, any number pinned.
pub struct Hosts<H> {
    pub active: Option<H>,
    pub pinned: Vec<H>,
}

impl<H: Tagged + Windowed> Hosts<H> {
    /// The window a pinned popup that takes the foreground now must go back to: `foreground` itself, unless it is another
    /// pinned popup's (that one let it go to this one): then the window that one took it from. `None`: nothing to go back
    /// to (no foreground, or the other popup had none). Never a window of a pinned popup.
    pub fn user_window(&self, foreground: isize) -> Option<isize> {
        if foreground == 0 {
            return None;
        }
        match self.pinned.iter().find(|h| h.owns(foreground)) {
            Some(other) => Some(other.previous()).filter(|p| *p != 0),
            None => Some(foreground),
        }
    }
}

impl<H: Tagged> Hosts<H> {
    pub const fn new() -> Self {
        Self {
            active: None,
            pinned: Vec::new(),
        }
    }

    /// Makes `host` the active popup. The one that was active is returned (to be closed); pinned ones are left alone.
    pub fn open_active(&mut self, host: H) -> Option<H> {
        self.active.replace(host)
    }

    /// The active popup becomes pinned. `false` when there is none.
    pub fn pin_active(&mut self) -> bool {
        match self.active.take() {
            Some(host) => {
                self.pinned.push(host);
                true
            }
            None => false,
        }
    }

    /// Pinned popup `i` becomes the active one; a popup that was active is returned (to be closed).
    pub fn unpin(&mut self, i: usize) -> Option<H> {
        if i >= self.pinned.len() {
            return None;
        }
        let host = self.pinned.remove(i);
        self.active.replace(host)
    }

    /// Adds a popup that opens pinned. A pinned popup of the same widget exists already: `host` is returned, not added.
    pub fn add_pinned(&mut self, host: H) -> Option<H> {
        match host.tag() {
            Some(tag) if self.has_pinned(tag) => Some(host),
            _ => {
                self.pinned.push(host);
                None
            }
        }
    }

    pub fn has_pinned(&self, tag: &str) -> bool {
        self.pinned.iter().any(|h| h.tag() == Some(tag))
    }

    /// Takes the pinned popup of widget `tag` out of the list (to be closed).
    pub fn take_pinned(&mut self, tag: &str) -> Option<H> {
        let i = self.pinned.iter().position(|h| h.tag() == Some(tag))?;
        Some(self.pinned.remove(i))
    }
}

impl<H: Tagged> Default for Hosts<H> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(should_restore(0x1234, false, false, true, false));
        // Nobody is in front (the popup's window went away): back too.
        assert!(should_restore(0x1234, false, false, false, true));
        // The user already went to another program: it stays there.
        assert!(!should_restore(0x1234, false, false, false, false));
        // There was no window to go back to, or a pick opens another popup at once.
        assert!(!should_restore(0, false, false, true, false));
        assert!(!should_restore(0x1234, true, false, true, false));
    }

    #[test]
    fn a_pick_that_hands_the_foreground_to_a_tray_app_is_never_given_back_to_the_window_before() {
        // The right-click bug: the popover closed and gave the foreground back while the app was about to take it for its menu.
        for (ours, nobody) in [(true, false), (false, true), (true, true), (false, false)] {
            assert!(
                !should_restore(0x1234, false, true, ours, nobody),
                "ours {ours}, nobody in front {nobody}"
            );
        }
        // The same close without the hand-over still restores.
        assert!(should_restore(0x1234, false, false, true, false));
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
}
