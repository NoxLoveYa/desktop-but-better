//! The summon: the bars of a monitor that runs a fullscreen app come back over it while our launcher is used there
//! (docs/shell-design.md 4.4, "The launcher over a fullscreen app"). Pure: [`FullscreenState::observe_panel`] is
//! [`FullscreenState::observe_start`] with the launcher's panel and the cursor in it.
//!
//! * **While the panel is open** the bars of the monitor with the cursor are up (topmost at once, no restore delay, the
//!   auto-hiding dock revealed), and the bars of every other monitor that runs a fullscreen app are down: the summon
//!   follows the cursor, as the panel does.
//! * **The panel closes** ([`Panel::Closed`]): with a click on our own windows (the bars) or with a pick that hands the
//!   foreground to an app, the bars stay ([`Summon::Bars`]) while the cursor is on the monitor; any other way (Esc, a
//!   click away, the focus going elsewhere) ends the summon at once, the bars drop out of topmost.
//! * **A game that is not in front** ([`Summon::Hover`], owner 2026-12-09): while a monitor's front window is a fullscreen
//!   app that does not have the focus ([`Reach::Behind`], [`Reach::Ours`]) and the panel is not open, the bars of that
//!   monitor follow the mouse: up while the cursor is on the monitor, down (with the out run) when it leaves. The game
//!   taking the foreground ends it, and the bars stay down whatever the mouse does until the focus leaves the game again.
//! * **While the bars stay** they are the user's: Windows hands the foreground back to the game when the panel closes, and
//!   that is not the end of the summon, nor is a menu or popover of a bar that closes the same way. It ends when the
//!   cursor leaves the monitor, when a click lands on something that is not ours (the game), when the game becomes the
//!   foreground window again after another window had it (Alt+Tab), or when no fullscreen app is in front any more.
//! * **A transient focus reading** ([`Reach::Unsure`]) starts no hover and ends nothing but by the cursor leaving. No hover
//!   starts either when the mouse hook could not be installed ([`Input::hook_failed`]): nothing would end it, and a hover
//!   that started before the failure was known ends at the next judging.

use super::mouse::contains;
use super::{Focus, FullscreenState, Source, Step};

/// How the bars of a monitor stand in the summon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Summon {
    /// Not summoned: the plain fullscreen rule.
    #[default]
    Off,
    /// The panel is open and the cursor is on this monitor: the bars are up.
    Panel,
    /// The panel closed in a way that keeps the bars; they stay while the cursor is on the monitor. `left_game`: a
    /// window other than the game and ours had the focus since (the game coming back is then the user's).
    Bars { left_game: bool },
    /// No panel: the front window of the monitor is a fullscreen app that is not the foreground window, and the cursor is
    /// on this monitor: the bars are up. It ends when the cursor leaves, the game takes the foreground or goes away.
    Hover,
}

/// What a monitor's fullscreen app does for the focus (one reading).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// No fullscreen app is the front window of the monitor.
    Clear,
    /// The fullscreen app is the foreground window.
    Game,
    /// The fullscreen app is the front window of the monitor, another app has the focus.
    Behind,
    /// The fullscreen app is the front window of the monitor, a real window of ours has the focus ([`super::Focus::Ours`]:
    /// a bar, a menu, the launcher's panel).
    Ours,
    /// The fullscreen app is the front window of the monitor, the focus reading is transient ([`super::Focus::Keep`]: no
    /// foreground window for a moment, the Alt+Tab host, `ForegroundStaging`, a hidden window of ours). It starts no hover
    /// and ends nothing: the summon and the mouse hook stay as they were.
    Unsure,
}

impl Reach {
    /// A fullscreen app is the front window of the monitor without having the foreground: the cursor decides its bars.
    /// A transient reading ([`Reach::Unsure`]) is not one.
    pub fn unfocused(self) -> bool {
        matches!(self, Reach::Behind | Reach::Ours)
    }

    /// `source`: which window made the monitor fullscreen (`None`: none did). `focus`: the foreground window as read.
    pub fn of(source: Option<Source>, focus: Focus) -> Self {
        match source {
            None => Reach::Clear,
            Some(Source::Foreground) => Reach::Game,
            Some(_) => match focus {
                Focus::Ours => Reach::Ours,
                Focus::Keep => Reach::Unsure,
                _ => Reach::Behind,
            },
        }
    }
}

/// The launcher's panel as one reading finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    /// Not open, and it did not close since the last reading.
    Absent,
    Open,
    /// It closed since the last reading. `keep`: with a click on our windows or a pick that gives the foreground to an
    /// app (`launcher::summon`).
    Closed {
        keep: bool,
    },
}

/// What one monitor's rule is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Input {
    pub reach: Reach,
    pub panel: Panel,
    /// The cursor is on this monitor.
    pub here: bool,
    /// A click landed on this monitor on a window that is not ours.
    pub away: bool,
    /// Start is open on this monitor.
    pub start_here: bool,
    /// The mouse hook could not be installed: nothing would end a hover.
    pub hook_failed: bool,
}

impl Input {
    /// The bars of a monitor come up for the cursor: a fullscreen app is its front window without having the foreground,
    /// the cursor is on the monitor, and the mouse hook that ends the hover could be installed.
    fn hover_due(&self) -> bool {
        self.here && self.reach.unfocused() && !self.hook_failed
    }
}

/// What the app read besides the windows: the panel and the mouse, for all monitors at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub open: bool,
    /// The panel closed since the last reading: `Some(keep)`.
    pub closed: Option<bool>,
    pub cursor: Option<(i32, i32)>,
    /// The last click on a window that is not ours, where it landed.
    pub press_away: Option<(i32, i32)>,
    /// The mouse hook could not be installed (`mouse::failed`).
    pub hook_failed: bool,
}

impl Facts {
    /// The input of the monitor whose rectangle is `monitor`. A cursor that cannot be read is on no monitor: nothing is
    /// summoned for it, and a summon that holds ends.
    pub fn input(&self, reach: Reach, monitor: crate::bar::Rect, start_here: bool) -> Input {
        let panel = match (self.open, self.closed) {
            (true, _) => Panel::Open,
            (false, Some(keep)) => Panel::Closed { keep },
            (false, None) => Panel::Absent,
        };
        Input {
            reach,
            panel,
            here: self.cursor.is_some_and(|c| contains(monitor, c)),
            away: self.press_away.is_some_and(|p| contains(monitor, p)),
            start_here,
            hook_failed: self.hook_failed,
        }
    }
}

impl FullscreenState {
    /// The bars are up because of the launcher or the cursor ([`Summon`]).
    pub fn summoned(&self) -> bool {
        self.summon != Summon::Off
    }

    /// The bars are up because the cursor is on the monitor of a game that is not the foreground window.
    pub fn hovering(&self) -> bool {
        self.summon == Summon::Hover
    }

    /// Why the bars are up, for the dock's log line ("revealing: ..."). Meaningful while [`FullscreenState::summoned`].
    pub fn summon_reason(&self) -> &'static str {
        match self.summon {
            Summon::Hover => "the cursor is on a game monitor",
            Summon::Bars { .. } => "the launcher closed and kept the bars",
            Summon::Panel | Summon::Off => "the launcher is open",
        }
    }

    /// How the summon stands, for the log.
    pub fn describe_summon(&self) -> &'static str {
        match self.summon {
            Summon::Off => "off",
            Summon::Panel => "panel",
            Summon::Bars { .. } => "bars stay",
            Summon::Hover => "hover",
        }
    }

    /// [`FullscreenState::observe_start`] with the launcher's panel and the cursor (see the module).
    pub fn observe_panel(&mut self, i: Input) -> Step {
        let fullscreen = i.reach != Reach::Clear;
        match (self.summon, i.panel) {
            (_, Panel::Open) if fullscreen && i.here => self.show(Summon::Panel),
            (Summon::Panel | Summon::Bars { .. } | Summon::Hover, Panel::Open) => {
                self.end_summon(fullscreen)
            }
            (Summon::Panel | Summon::Bars { .. } | Summon::Hover, Panel::Closed { keep }) => {
                if keep && i.here && fullscreen {
                    self.summon = Summon::Bars { left_game: false };
                    Step::None
                } else {
                    self.end_summon(fullscreen)
                }
            }
            (Summon::Panel, Panel::Absent) => self.end_summon(fullscreen),
            (Summon::Bars { left_game }, Panel::Absent) => self.held(i, left_game),
            (Summon::Hover, Panel::Absent) => self.hovered(i),
            (Summon::Off, Panel::Absent | Panel::Closed { .. }) if i.hover_due() => {
                self.show(Summon::Hover)
            }
            (Summon::Off, _) => self.observe_start(fullscreen, i.start_here),
        }
    }

    /// The bars are topmost at once for `summon`: the panel is open over a fullscreen app with the cursor here, or the
    /// cursor is on the monitor of a game that is not in front.
    fn show(&mut self, summon: Summon) -> Step {
        let hidden = self.on;
        self.summon = summon;
        self.on = false;
        self.restoring = false;
        self.restore_at = None;
        if hidden {
            Step::Restore
        } else {
            Step::None
        }
    }

    /// The summon is over: the plain rule again, which drops the bars at once when a fullscreen app is in front.
    fn end_summon(&mut self, fullscreen: bool) -> Step {
        self.summon = Summon::Off;
        self.observe(fullscreen)
    }

    /// The bars are up for the cursor: they stay while it is here and the game is still not the foreground window. A hook
    /// that turns out to have failed (it is read before the judging installs it, so the first hover may have started)
    /// ends the hover too: nothing would.
    fn hovered(&mut self, i: Input) -> Step {
        match i.reach {
            _ if !i.here || i.hook_failed => self.end_summon(i.reach != Reach::Clear),
            Reach::Clear => self.end_summon(false),
            Reach::Game => self.end_summon(true),
            Reach::Behind | Reach::Ours | Reach::Unsure => Step::None,
        }
    }

    /// The bars stay, the panel is closed: what ends it.
    fn held(&mut self, i: Input, left_game: bool) -> Step {
        let fullscreen = i.reach != Reach::Clear;
        if i.away || !i.here {
            return self.end_summon(fullscreen);
        }
        match i.reach {
            Reach::Clear => self.end_summon(false),
            Reach::Game if left_game => self.end_summon(true),
            Reach::Behind => {
                self.summon = Summon::Bars { left_game: true };
                Step::None
            }
            Reach::Game | Reach::Ours | Reach::Unsure => Step::None,
        }
    }
}

#[cfg(test)]
mod tests;
