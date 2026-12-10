//! The pointer in the Sound popover: hover, press, drag, release, and the wheel.

use super::layout::{Target, WheelTarget};
use super::{stepped, Drag, Volume, Wheel};

impl Volume {
    pub(super) fn on_move(&mut self, x: i32, y: i32) -> bool {
        let mut changed = false;
        match self.dragging.clone() {
            Some(Drag::Master) => changed |= self.press_track(x),
            Some(Drag::App(key)) => changed |= self.press_app(&key, x),
            None => {}
        }
        let hit = self.target_at(x, y);
        if hit != self.hover {
            self.hover = hit;
            changed = true;
        }
        changed | self.follow_pointer(x, y)
    }

    /// Tracks whether the pointer is in the Apps section. A row whose app ended stays while it is; once it is out the
    /// rows close up.
    fn follow_pointer(&mut self, x: i32, y: i32) -> bool {
        let inside = self
            .layout
            .apps_section
            .contains(x - self.glass.left, y - self.glass.top);
        if inside == self.in_apps || self.dragging.is_some() {
            return false;
        }
        self.in_apps = inside;
        if inside || !self.mixer.iter().any(|r| r.gone) {
            return false;
        }
        self.refresh_mixer();
        self.rebuild();
        true
    }

    pub(super) fn on_down(&mut self, x: i32, y: i32, primary: bool) -> bool {
        let before = self.pressed;
        let hit = self.target_at(x, y);
        self.pressed = hit.filter(|t| primary && self.actionable(*t));
        // The plate takes its pressed colour (or goes back to the hover one: another button went down).
        let mut changed = self.pressed.is_some() || before.is_some();
        match self.pressed {
            Some(Target::Track) => {
                self.dragging = Some(Drag::Master);
                self.focus = Some(Target::Track);
                self.press_track(x);
                // The thumb takes the accent while the slider is held, even when the value did not move.
                changed = true;
            }
            Some(Target::AppTrack(i)) => {
                if let Some(key) = self.app(i).map(|r| r.key.clone()) {
                    self.dragging = Some(Drag::App(key.clone()));
                    self.focus = Some(Target::AppTrack(i));
                    self.press_app(&key, x);
                    changed = true;
                }
            }
            _ => {}
        }
        changed
    }

    pub(super) fn on_up(&mut self, x: i32, y: i32, primary: bool) -> Result<bool, super::Reply> {
        let mut changed = primary && self.dragging.take().is_some();
        if let Some(pressed) = self.pressed.take() {
            // The pressed plate goes back to the hover one, whatever the button.
            changed = true;
            if primary && self.target_at(x, y) == Some(pressed) {
                changed |= self.activate(pressed)?;
            }
        }
        Ok(changed)
    }

    /// The wheel over an app row steps that app by one notch of `WHEEL_STEP_PERCENT`; elsewhere over the popover it
    /// steps the master slider. A precision wheel's small steps add up.
    pub(super) fn on_wheel(&mut self, x: i32, y: i32, delta: i32) -> bool {
        match self
            .layout
            .wheel_target(x - self.glass.left, y - self.glass.top)
        {
            WheelTarget::Master => {
                let notches = self.wheel.push(delta);
                notches != 0 && {
                    let target = stepped(self.state.percent(), notches);
                    self.set_volume(target as f32 / 100.0)
                }
            }
            WheelTarget::App(i) => {
                let Some(row) = self.app(i).filter(|r| !r.gone).cloned() else {
                    return false;
                };
                if self.app_wheel.1.as_ref() != Some(&row.key) {
                    self.app_wheel = (Wheel::default(), Some(row.key.clone()));
                }
                let notches = self.app_wheel.0.push(delta);
                notches != 0
                    && self.set_app_volume(&row.key, stepped(row.percent(), notches) as f32 / 100.0)
            }
        }
    }
}
