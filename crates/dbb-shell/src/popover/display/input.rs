//! The pointer and the actions of the display popover: press and drag on a slider, a click on a pill, a mode row or the
//! settings row, the wheel over a slider.

use super::keys::wheel_target;
use super::layout::{percent_at, Target};
use super::model::{Pill, Slider};
use super::{reply, Display};
use crate::popup::{Event, Reply, TimerRequest};

impl Display {
    pub(super) fn on_event(&mut self, event: Event) -> Reply {
        let mut changed = false;
        match event {
            Event::MouseMove { x, y } => {
                if let Some(i) = self.dragging {
                    changed |= self.press_track(i, x);
                }
                let hit = self.target_at(x, y);
                if hit != self.hover {
                    self.hover = hit;
                    changed = true;
                }
            }
            Event::MouseDown { x, y, primary } => changed |= self.mouse_down(x, y, primary),
            Event::MouseUp { x, y, primary } => match self.mouse_up(x, y, primary) {
                Ok(moved) => changed |= moved,
                Err(reply) => return reply,
            },
            // Nobody will release the button: the press and the slider drag end here.
            Event::CaptureLost => {
                changed |= self.pressed.take().is_some();
                match self.end_drag() {
                    Ok(moved) => changed |= moved,
                    Err(reply) => return reply,
                }
            }
            Event::Key(vk) => match self.key(vk) {
                Ok(moved) => changed |= moved,
                Err(reply) => return reply,
            },
            // The wheel over a slider moves it by whole notches; a precision wheel adds up.
            Event::Wheel { x, y, delta } => {
                if let Some(Target::Slider(i)) = self.target_at(x, y) {
                    let notches = self.wheel.push(delta);
                    if notches != 0 {
                        if let Some(Slider::Level(now)) =
                            self.model.displays.get(i).map(|d| d.slider)
                        {
                            changed |= self.set_level(i, wheel_target(now, notches));
                        }
                    }
                }
            }
            Event::Char(_)
            | Event::Timer
            | Event::MiddleDown { .. }
            | Event::MiddleUp { .. }
            | Event::AltUp
            | Event::Frame { .. }
            | Event::KeyRepeat(_) => {}
        }
        reply(changed)
    }

    fn mouse_down(&mut self, x: i32, y: i32, primary: bool) -> bool {
        let before = self.pressed;
        // Only a pill, a mode row, the settings row and a slider take a press.
        self.pressed = self.target_at(x, y).filter(|_| primary);
        let mut changed = self.pressed.is_some() || before.is_some();
        if let Some(Target::Slider(i)) = self.pressed {
            self.dragging = Some(i);
            self.focus = self.pressed;
            self.press_track(i, x);
            // The thumb takes the accent while the slider is held, even when the value did not move.
            changed = true;
        }
        changed
    }

    /// `Err(reply)` when the click closes the popover.
    fn mouse_up(&mut self, x: i32, y: i32, primary: bool) -> Result<bool, Reply> {
        let mut changed = false;
        if primary {
            changed = self.end_drag()?;
        }
        let Some(pressed) = self.pressed.take() else {
            return Ok(changed);
        };
        // The pressed plate goes back to the hover one, whatever the button.
        changed = true;
        if primary && self.target_at(x, y) == Some(pressed) {
            match pressed {
                Target::Pill(i) => {
                    self.toggle_hdr(i);
                }
                Target::Mode(i) => self.pick_mode(i)?,
                Target::Settings => return Err(self.open_settings()),
                Target::Slider(_) => {}
            }
        }
        Ok(changed)
    }

    /// Ends the slider drag, if there is one, and reads the news that came while it lasted (`external_changed` skips it).
    /// `Ok(true)` when something must be drawn again; `Err(reply)` when the popover closes.
    fn end_drag(&mut self) -> Result<bool, Reply> {
        if self.dragging.take().is_none() {
            return Ok(false);
        }
        if !self.reload_skipped {
            return Ok(true);
        }
        let reply = self.refresh();
        if reply.close {
            return Err(reply);
        }
        Ok(true)
    }

    /// Sets slider `i` to the pointer's place at screen x `x`.
    fn press_track(&mut self, i: usize, x: i32) -> bool {
        let Some(b) = self.layout.displays.get(i) else {
            return false;
        };
        let percent = percent_at(x - self.glass.left, b.track.x, b.track.w);
        self.set_level(i, percent)
    }

    /// Sets the brightness of display `i`: the worker through the host, the popover's copy at once. `true` when the shown
    /// level changed.
    pub(super) fn set_level(&mut self, i: usize, percent: u8) -> bool {
        let (Some(row), Some(display)) = (self.model.displays.get_mut(i), self.displays.get(i))
        else {
            return false;
        };
        let Slider::Level(now) = row.slider else {
            return false;
        };
        if percent == now {
            return false;
        }
        row.slider = Slider::Level(percent);
        let target = display.target;
        self.host.write(display, percent);
        self.remember_level(target, percent);
        true
    }

    /// Flips the HDR of display `i`; the pill shows the state it is going to, dimmed, until the worker reports.
    pub(super) fn toggle_hdr(&mut self, i: usize) -> bool {
        let (Some(row), Some(display)) = (self.model.displays.get_mut(i), self.displays.get(i))
        else {
            return false;
        };
        let on = match row.pill {
            Some(Pill::Off) => true,
            Some(Pill::On) => false,
            _ => return false,
        };
        row.pill = Some(Pill::Switching { on });
        row.note = None;
        self.hdr_failed.retain(|t| *t != display.target);
        self.host.set_hdr(display, on);
        true
    }

    /// Asks for mode row `i` and closes the popover; nothing for a dimmed row or the current one.
    pub(super) fn pick_mode(&mut self, i: usize) -> Result<(), Reply> {
        let Some(row) = self.model.modes.get(i).copied() else {
            return Ok(());
        };
        if !row.enabled || row.current {
            return Ok(());
        }
        self.host.set_mode(row.mode);
        Err(Reply {
            redraw: false,
            close: true,
            timer: TimerRequest::Keep,
        })
    }

    /// Opens the Settings page of the displays; the popover closes.
    pub(super) fn open_settings(&mut self) -> Reply {
        self.host.settings();
        Reply {
            redraw: false,
            close: true,
            timer: TimerRequest::Keep,
        }
    }
}
