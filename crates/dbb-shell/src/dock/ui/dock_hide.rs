//! `impl DockUi`: what the app tells the auto-hiding docks (`dock.space = autohide`): the front windows, a fullscreen app,
//! the trigger, Start.

use super::{each, DockUi};
use crate::bar::window::BarWindow;
use crate::dock::autohide;
use crate::dock::dodge;
use crate::dock::input;
use crate::dock::trigger::Event;

impl DockUi {
    /// A front window changed, moved, hid, showed or went away (`dodge::read`): every auto-hiding dock judges whether
    /// the front window of its own monitor covers its glass and hides or comes back accordingly (after the leave time,
    /// see `autohide`).
    pub fn set_front(&mut self, bars: &mut [BarWindow], front: dodge::Fronts) {
        if !self.shared.take_front(front) {
            return;
        }
        let front = &self.shared.front;
        each(&mut self.views, bars, |v, b| {
            v.sync_cover(b, front);
            v.check_trigger(b);
        });
        self.sync_timer();
    }

    /// Dock `bar` is in the auto-hide mode: it has its own reveal, which the summon of the bars uses.
    pub fn autohides(&self, bar: &BarWindow) -> bool {
        self.views
            .iter()
            .any(|v| v.bar == bar.hwnd() && v.ah.is_some())
    }

    /// A fullscreen app runs (or stopped running) on the monitor of dock `bar`: its reveal trigger is not there.
    pub fn set_fullscreen(&mut self, bar: &mut BarWindow, on: bool) {
        if let Some(v) = self.views.iter_mut().find(|v| v.bar == bar.hwnd()) {
            if v.fullscreen != on {
                v.fullscreen = on;
                v.sync_trigger(&self.shared.monitors);
                // A trigger that is hidden is not under the cursor.
                v.trigger_over &= !on;
                v.sync_over(bar);
            }
            // Next to `bar.set_topmost`: the trigger goes back on top of the topmost windows too.
            if !on {
                if let Some(t) = &v.trigger {
                    t.raise();
                }
            }
        }
        self.sync_timer();
    }

    /// The cursor entered or left the reveal trigger window `window`, or moved on it while the dock is up (`event`). A
    /// reveal that leaves the dock down is said in the log, with every input of the rule. A move only brings the dock up to
    /// date with the cursor: the strip under the glass is part of the dock's hover area (`View::hover_holds`).
    pub(super) fn on_trigger(&mut self, bars: &mut [BarWindow], window: usize, event: Event) {
        let mut owned = false;
        let sh = &mut self.shared;
        each(&mut self.views, bars, |v, b| {
            let Some(t) = v.trigger.as_ref().filter(|t| t.hwnd() == window as isize) else {
                return;
            };
            owned = true;
            if event == Event::Move {
                t.take_move();
                // A hiding dock hears only leaves, and the frames of its slide read them; a rising one follows the
                // cursor's x through these moves (its frames only turn the hover on or off).
                if v.ah.is_some_and(|m| m.phase() == autohide::Phase::Hiding) {
                    return;
                }
            } else {
                v.trigger_over = event == Event::Enter;
            }
            // The cursor passed between the trigger and the dock: the dock hears it from the system, not from a
            // message of its own window (see `View::sync_cursor`). Before `sync_over`, so the rule sees both at once.
            v.sync_cursor(sh, b, Some(event));
            v.sync_over(b);
            if let (Event::Enter, Some(m)) = (event, v.ah.filter(autohide::Machine::is_hidden)) {
                autohide::notes::refused(
                    &b.device,
                    "the cursor entered the trigger",
                    &m,
                    v.fullscreen,
                );
            }
        });
        if event == Event::Enter && !owned {
            autohide::notes::stray_trigger(window);
        }
        self.after_mouse(bars);
    }

    /// `dock.reveal_zone_px` changed: only the height of the trigger's band is another, so the docks reshape it and do
    /// not lay out.
    pub fn set_reveal_zone(&mut self, px: u32) {
        self.shared.settings.reveal_zone_px = px;
        let monitors = &self.shared.monitors;
        for v in &mut self.views {
            v.settings.reveal_zone_px = px;
            v.sync_trigger(monitors);
        }
    }

    /// A mouse button went down or up on a trigger window (`window`, `msg`: `glass_window::unpack_input` of the message's
    /// `wParam`; `lparam` as [`input::decode`] reads it, in the trigger's pixels). The band takes the click, but a press
    /// that landed on the dock (a magnified icon during the 200 ms reveal or while hovered) and the release of a press the
    /// dock holds are the dock's: it hears them as if its own window had (`View::route_click`). Nothing is activated.
    pub(super) fn on_trigger_button(
        &mut self,
        bars: &mut [BarWindow],
        window: u32,
        msg: u32,
        lparam: isize,
    ) {
        let Some(m) = input::decode(msg, lparam) else {
            return;
        };
        let sh = &mut self.shared;
        each(&mut self.views, bars, |v, b| {
            let Some(trigger) = v.trigger.as_ref().filter(|t| t.hwnd() as u32 == window) else {
                return;
            };
            let Some(bounds) = trigger.bounds() else {
                return;
            };
            if let Some(routed) = v.route_click(b.glass().rect(), bounds, m) {
                v.on_mouse(sh, b, routed);
            }
        });
        self.after_mouse(bars);
    }

    /// Start (or search) is open on the monitor `held` (`None`: it is not open), or our launcher or the cursor on a game
    /// monitor holds its bars up (`held` is the device and the reason for the log). The auto-hiding dock on that monitor
    /// slides in and stays while that lasts; the other docks do not hear of it. When it ends, the dock's own rule decides
    /// again (the leave time, unless the cursor or a menu holds it). Docks not in autohide mode ignore it.
    pub fn start_on(&mut self, bars: &mut [BarWindow], held: Option<(&str, &'static str)>) {
        let device = held.map(|(d, _)| d);
        let why = held.map_or(autohide::START_REASON, |(_, why)| why);
        each(&mut self.views, bars, |v, b| {
            v.sync_start(b, autohide::start_on_monitor(device, &b.device), why)
        });
        self.sync_timer();
    }
}
