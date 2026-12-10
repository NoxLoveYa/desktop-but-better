//! The pointer in the microphone popover: hover, press, drag, release, and the wheel.

use super::layout::Target;
use super::{stepped, Microphone};

impl Microphone {
    pub(super) fn on_move(&mut self, x: i32, y: i32) -> bool {
        let mut changed = false;
        if self.dragging {
            changed |= self.press_track(x);
        }
        let hit = self.target_at(x, y);
        if hit != self.hover {
            self.hover = hit;
            changed = true;
        }
        changed
    }

    pub(super) fn on_down(&mut self, x: i32, y: i32, primary: bool) -> bool {
        let before = self.pressed;
        let hit = self.target_at(x, y);
        self.pressed = hit.filter(|t| primary && self.actionable(*t));
        // The plate takes its pressed colour (or goes back to the hover one: another button went down).
        let mut changed = self.pressed.is_some() || before.is_some();
        if self.pressed == Some(Target::Track) {
            self.dragging = true;
            self.focus = Some(Target::Track);
            self.press_track(x);
            // The thumb takes the accent while the slider is held, even when the value did not move.
            changed = true;
        }
        changed
    }

    pub(super) fn on_up(&mut self, x: i32, y: i32, primary: bool) -> Result<bool, super::Reply> {
        let mut changed = primary && std::mem::take(&mut self.dragging);
        if let Some(pressed) = self.pressed.take() {
            // The pressed plate goes back to the hover one, whatever the button.
            changed = true;
            if primary && self.target_at(x, y) == Some(pressed) {
                changed |= self.activate(pressed)?;
            }
        }
        Ok(changed)
    }

    /// The wheel over the popover steps the level slider by one notch of `WHEEL_STEP_PERCENT`; a precision wheel's small
    /// steps add up.
    pub(super) fn on_wheel(&mut self, _x: i32, _y: i32, delta: i32) -> bool {
        let notches = self.wheel.push(delta);
        notches != 0 && {
            let target = stepped(self.state.percent(), notches);
            self.set_volume(target as f32 / 100.0)
        }
    }
}
