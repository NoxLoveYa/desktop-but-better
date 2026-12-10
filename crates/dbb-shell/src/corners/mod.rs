//! Hot corners (`docs/dock-extras.md` 6): the cursor resting in a screen corner runs an action. One invisible 1 × 1 pixel
//! window per enabled true corner ([`window`]) tells the app about the visit; the rule that decides whether the visit
//! fires is pure ([`machine`]), as is the choice of corners ([`geometry`]). No hook, no timer, no polling: nothing runs
//! while the cursor is elsewhere, and with every corner `none` no window exists.
//!
//! The app owns one [`Corners`]. It calls [`Corners::apply`] when the settings or the monitors change (and after the
//! bars are laid out, [`Corners::raise_all`]), [`Corners::set_fullscreen`] when a monitor's fullscreen state changes,
//! [`Corners::raise_covered`] on a foreground change, and [`Corners::on_message`] for `WM_APP_CORNER`.

pub(crate) mod actions;
mod geometry;
mod machine;
mod window;

use dbb_config::{CornerAction, HotCorners};
use windows::Win32::Foundation::POINT;

pub use geometry::Corner;
use geometry::Want;
use machine::{Facts, Kind, Posted, Step, Visit};
use window::CornerWindow;

use crate::bar::Rect;

/// A monitor as the corners need it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    /// `rcMonitor`, physical pixels.
    pub rect: Rect,
    /// A fullscreen app runs on it (`FullscreenState::hidden`): its corner windows are hidden.
    pub fullscreen: bool,
}

/// A corner whose dwell ended: run its action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fired {
    /// Index into the `screens` of the last [`Corners::apply`].
    pub monitor: usize,
    pub corner: Corner,
    pub action: CornerAction,
}

/// A mouse button message the corner window took: the app hands it on to a bar of ours that has input at `point`
/// (decision D4: where no bar is, the press on that pixel is lost).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Press {
    pub monitor: usize,
    pub corner: Corner,
    /// The corner pixel, screen coordinates.
    pub point: POINT,
    /// `WM_LBUTTONDOWN`, `WM_RBUTTONUP` ...
    pub msg: u32,
    /// The `MK_*` flags of the message.
    pub keys: u16,
}

/// What the app does after a `WM_APP_CORNER`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    Fire(Fired),
    Press(Press),
}

struct Slot {
    want: Want,
    /// `None`: creation failed (logged once); the corner stays off until its place changes or it is turned off.
    win: Option<CornerWindow>,
    visit: Visit,
    shown: bool,
}

impl Slot {
    fn new(want: Want, delay_ms: u32) -> Self {
        let win = match CornerWindow::new(want.point, delay_ms) {
            Ok(win) => Some(win),
            Err(e) => {
                log::warn!("hot corner {:?}: {e}; off for this run", want.corner);
                None
            }
        };
        Self {
            want,
            win,
            visit: Visit::default(),
            shown: false,
        }
    }
}

/// The corner windows of the shell.
#[derive(Default)]
#[allow(dead_code)] // first caller: X9
pub struct Corners {
    screens: Vec<Screen>,
    slots: Vec<Slot>,
}

#[allow(dead_code)] // first caller: X9
impl Corners {
    /// No window at all: every corner is `none`, or nothing was applied yet.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Brings the windows to `cfg` on `screens`: makes the ones that are new, destroys the ones whose corner went `none`
    /// or stopped being a true corner, keeps the others (their action and delay follow), and shows or hides each by its
    /// monitor's fullscreen state. Call it on a settings change and a monitor change.
    pub fn apply(&mut self, cfg: &HotCorners, screens: &[Screen]) {
        self.screens = screens.to_vec();
        let rects: Vec<Rect> = screens.iter().map(|s| s.rect).collect();
        let wanted = geometry::wanted(cfg, &rects);
        self.slots
            .retain(|s| wanted.iter().any(|w| w.same_place(&s.want)));
        for w in wanted {
            match self.slots.iter_mut().find(|s| s.want.same_place(&w)) {
                Some(s) => s.want = w,
                None => self.slots.push(Slot::new(w, cfg.delay_ms)),
            }
        }
        for win in self.slots.iter().filter_map(|s| s.win.as_ref()) {
            win.set_delay(cfg.delay_ms);
        }
        self.sync();
    }

    /// The fullscreen state of monitor `monitor` (an index of the last [`Corners::apply`]) changed. Only a change does
    /// anything: the windows of the monitor hide or come back.
    pub fn set_fullscreen(&mut self, monitor: usize, on: bool) {
        if let Some(s) = self.screens.get_mut(monitor) {
            if s.fullscreen != on {
                s.fullscreen = on;
                self.sync();
            }
        }
    }

    fn sync(&mut self) {
        for slot in &mut self.slots {
            let Some(win) = &slot.win else { continue };
            let fullscreen = self
                .screens
                .get(slot.want.monitor)
                .is_some_and(|s| s.fullscreen);
            if slot.shown == !fullscreen {
                continue;
            }
            // A leave that was tracked will not come once the window is hidden, and a new window has no visit yet.
            slot.visit = Visit::default();
            slot.shown = !fullscreen;
            if slot.shown {
                win.show();
            } else {
                win.hide();
            }
        }
    }

    /// Puts every shown window on top of the topmost windows: after the bars were laid out (the corner pixel wins over
    /// a full-width dock's trigger).
    pub fn raise_all(&self) {
        for win in self.shown() {
            win.raise();
        }
    }

    /// On a foreground change: raises the windows another topmost window covers (one `WindowFromPoint` each, no
    /// messages).
    pub fn raise_covered(&self) {
        for win in self.shown() {
            if win.is_covered() {
                win.raise();
            }
        }
    }

    fn shown(&self) -> impl Iterator<Item = &CornerWindow> {
        self.slots
            .iter()
            .filter(|s| s.shown)
            .filter_map(|s| s.win.as_ref())
    }

    /// A `WM_APP_CORNER` (`wParam` = `hwnd`, `lParam` = `lparam`). `locked`: the session is locked; `popup_open`: a popup of
    /// ours is open. A message of a window that is gone or hidden meanwhile is ignored.
    pub fn on_message(
        &mut self,
        hwnd: isize,
        lparam: isize,
        locked: bool,
        popup_open: bool,
    ) -> Outcome {
        let Some(slot) = self
            .slots
            .iter_mut()
            .find(|s| s.shown && s.win.as_ref().is_some_and(|w| w.hwnd() == hwnd))
        else {
            return Outcome::Nothing;
        };
        let posted = Posted::unpack(lparam);
        let facts = Facts {
            fullscreen: self
                .screens
                .get(slot.want.monitor)
                .is_some_and(|s| s.fullscreen),
            locked,
            popup_open,
        };
        let want = slot.want;
        match machine::on_event(&mut slot.visit, posted.event(), &facts) {
            Step::Fire => Outcome::Fire(Fired {
                monitor: want.monitor,
                corner: want.corner,
                action: want.action,
            }),
            Step::Nothing if posted.kind == Kind::Button => Outcome::Press(Press {
                monitor: want.monitor,
                corner: want.corner,
                point: want.point,
                msg: posted.msg,
                keys: posted.keys,
            }),
            Step::Nothing => Outcome::Nothing,
        }
    }
}
