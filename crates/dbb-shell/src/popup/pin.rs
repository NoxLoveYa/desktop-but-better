//! Pinned popups, the pure part (docs/shell-design.md 4.1 "Menu, popover"): what mode a popup is in and how it reacts to
//! losing the foreground or an outside press, where the foreground goes back to, and the list of hosts (one active popup
//! and any number of pinned ones). No window is touched here, so the rules are unit-tested.

/// How a popup holds the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The one open popup: it has the foreground, and the mouse capture unless its content does not hold the mouse
    /// (`Content::holds_mouse`: the launcher's panel takes it only for a press), and an outside click, a focus loss or a
    /// display change closes it.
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

    /// The popup takes the mouse capture when it opens: an active popup whose content holds the mouse
    /// (`Content::holds_mouse`). A pinned one never does.
    pub fn captures_at_open(self, holds_mouse: bool) -> bool {
        !self.is_pinned() && holds_mouse
    }

    /// A press on the popup holds the capture until the button goes up (a drag goes on outside the popup): every pinned
    /// popup, and an active one that does not hold the mouse at rest. One that holds it has the capture already.
    pub fn press_captures(self, holds_mouse: bool) -> bool {
        self.is_pinned() || !holds_mouse
    }

    /// What `event` does to the capture held for a press (`Host::hold_for_press`): nothing for a popup that holds the mouse
    /// at rest (`press_captures`), else a press takes it and the last button going up lets it go. `button_down` answers
    /// whether a mouse button is still down; it is asked for a release only, so a second button's release ends no drag.
    pub fn hold(
        self,
        holds_mouse: bool,
        event: super::Event,
        button_down: impl FnOnce() -> bool,
    ) -> Hold {
        if !self.press_captures(holds_mouse) {
            Hold::Keep
        } else if event.is_press() {
            Hold::Take
        } else if event.is_release() && !button_down() {
            Hold::Release
        } else {
            Hold::Keep
        }
    }

    /// The wheel at a point over the popup's glass (`over_glass`) or not. The system sends the wheel to the foreground
    /// window when "scroll inactive windows" is off, so an active popup that does not hold the mouse can hear it over a
    /// bar: it leaves it alone there. Any other popup hears it as it always did.
    pub fn hears_wheel(self, holds_mouse: bool, over_glass: bool) -> bool {
        over_glass || holds_mouse || self.is_pinned()
    }
}

/// What a held press does with the mouse capture for one event (`Host::hold_for_press`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// A button went down: the popup takes the capture (when it has none).
    Take,
    /// The last button went up: the capture goes.
    Release,
    /// Nothing changes: not a button event, or a button went up while another one is still down (the drag goes on).
    Keep,
}

/// The press on a bar (the top bar, the dock) closes the active popup when that popup does not hold the mouse
/// (`active_holds_mouse`: the answer of `Content::holds_mouse`, `None` without an active popup). One that holds it never
/// sees the press (its capture takes it, and an outside press closes it by itself).
pub fn press_on_bar_closes(active_holds_mouse: Option<bool>) -> bool {
    active_holds_mouse == Some(false)
}

/// What `sync_pinned` does with one pinned popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// Its monitor is gone, or it has no use hidden (`closes_when_hidden`) and a fullscreen app covers its monitor.
    Close,
    /// Stays; hidden (`true`) while a fullscreen app runs on its monitor.
    Keep { hidden: bool },
}

/// The fate of a pinned popup on `device` (`None`: on no monitor at all) when the monitors are `present` and a fullscreen
/// app runs on `fullscreen`. `closes_when_hidden`: the popup would be left on screen with nothing to end it (the dock's
/// hover preview, whose dock is hidden by the fullscreen app too).
pub fn fate(
    device: Option<&str>,
    present: &[String],
    fullscreen: &[String],
    closes_when_hidden: bool,
) -> Fate {
    let Some(device) = device.filter(|d| present.iter().any(|p| p == d)) else {
        return Fate::Close;
    };
    let hidden = fullscreen.iter().any(|f| f == device);
    if hidden && closes_when_hidden {
        Fate::Close
    } else {
        Fate::Keep { hidden }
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
///
/// Never when the user went elsewhere (`away`: a press landed on another program's window, or the activation left the
/// popup): the choice stands. A press is seen before the window under it takes the foreground, so the restore would put the
/// window the user just left (a game) back in front of the one they clicked.
pub fn should_restore(
    previous: isize,
    handed_over: bool,
    to_app: bool,
    away: bool,
    foreground_is_ours: bool,
    nobody_in_front: bool,
) -> bool {
    previous != 0 && !handed_over && !to_app && !away && (foreground_is_ours || nobody_in_front)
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

    /// The active popup is the one of widget `tag`.
    pub fn active_is(&self, tag: &str) -> bool {
        self.active.as_ref().is_some_and(|h| h.tag() == Some(tag))
    }

    /// Takes the active popup out of the list (to be closed) when it is the one of widget `tag`; any other stays.
    pub fn take_active_of(&mut self, tag: &str) -> Option<H> {
        if self.active_is(tag) {
            self.active.take()
        } else {
            None
        }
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
mod tests;
