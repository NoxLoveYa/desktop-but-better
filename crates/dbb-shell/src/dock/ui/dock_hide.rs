//! `impl DockUi`: what the app tells the auto-hiding docks (`dock.space = autohide`): the front windows, a fullscreen app,
//! the trigger, Start.

use super::{each, DockUi};
use crate::bar::window::BarWindow;
use crate::dock::autohide;
use crate::dock::dodge;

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

    /// The cursor entered (`over`) or left the reveal trigger window `window`. A reveal that leaves the dock down is said
    /// in the log, with every input of the rule.
    pub(super) fn on_trigger(&mut self, bars: &mut [BarWindow], window: usize, over: bool) {
        let mut owned = false;
        let sh = &mut self.shared;
        each(&mut self.views, bars, |v, b| {
            if v.trigger
                .as_ref()
                .is_some_and(|t| t.hwnd() == window as isize)
            {
                owned = true;
                v.trigger_over = over;
                v.sync_over(b);
                // The cursor passed between the trigger and the dock: the dock hears it from the system, not from a
                // message of its own window (see `View::sync_cursor`).
                v.sync_cursor(sh, b);
                if let (true, Some(m)) = (over, v.ah.filter(autohide::Machine::is_hidden)) {
                    autohide::notes::refused(
                        &b.device,
                        "the cursor entered the trigger",
                        &m,
                        v.fullscreen,
                    );
                }
            }
        });
        if over && !owned {
            autohide::notes::stray_trigger(window);
        }
        self.sync_timer();
    }

    /// Start (or search) is open on the monitor `device` (`None`: it is not open). The auto-hiding dock on that monitor
    /// slides in and stays while Start is open; the other docks do not hear of it. When Start closes, the dock's own rule
    /// decides again (the leave time, unless the cursor or a menu holds it). Docks not in autohide mode ignore it.
    pub fn start_on(&mut self, bars: &mut [BarWindow], device: Option<&str>) {
        each(&mut self.views, bars, |v, b| {
            v.sync_start(b, autohide::start_on_monitor(device, &b.device))
        });
        self.sync_timer();
    }
}
