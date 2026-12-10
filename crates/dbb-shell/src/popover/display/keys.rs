//! The keyboard of the display popover (`docs/display-item.md` 4.5): Tab walks the sliders, the HDR pills, the mode rows
//! and the settings row; arrows, Page Up and Down, Home and End move the focused slider; Up and Down walk the mode rows;
//! Enter or Space presses the focused control; Escape closes.

use super::layout::Target;
use super::model::{Model, Slider};
use super::{
    Display, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT,
    VK_SPACE, VK_TAB, VK_UP,
};
use crate::popup::{Reply, TimerRequest};

/// What an arrow key changes: five percent.
pub const KEY_STEP: i32 = 5;
pub const PAGE_STEP: i32 = 10;

/// The percent a key sets from `percent`: `None` for a key the slider does not use.
pub fn key_target(vk: u32, percent: u8) -> Option<u8> {
    let by = |d: i32| (i32::from(percent) + d).clamp(0, 100) as u8;
    match vk {
        VK_LEFT | VK_DOWN => Some(by(-KEY_STEP)),
        VK_RIGHT | VK_UP => Some(by(KEY_STEP)),
        VK_NEXT => Some(by(-PAGE_STEP)),
        VK_PRIOR => Some(by(PAGE_STEP)),
        VK_HOME => Some(0),
        VK_END => Some(100),
        _ => None,
    }
}

/// `percent` moved by `notches` wheel notches of [`KEY_STEP`], within 0 to 100.
pub fn wheel_target(percent: u8, notches: i32) -> u8 {
    (i32::from(percent) + notches * KEY_STEP).clamp(0, 100) as u8
}

/// The controls Tab visits, in order: the sliders that move, the pills that take a click, the mode rows that take a
/// click, the settings row.
pub fn focus_order(model: &Model) -> Vec<Target> {
    let sliders = model
        .displays
        .iter()
        .enumerate()
        .filter(|(_, d)| matches!(d.slider, Slider::Level(_)))
        .map(|(i, _)| Target::Slider(i));
    let pills = model
        .displays
        .iter()
        .enumerate()
        .filter(|(_, d)| d.pill.is_some_and(|p| p.clickable()))
        .map(|(i, _)| Target::Pill(i));
    let modes = model
        .modes
        .iter()
        .enumerate()
        .filter(|(_, m)| m.enabled && !m.current)
        .map(|(i, _)| Target::Mode(i));
    sliders
        .chain(pills)
        .chain(modes)
        .chain([Target::Settings])
        .collect()
}

/// Where Tab goes from `focus`: the next control of `order`, round; the first when nothing (or something that left the
/// ring) has the focus.
pub fn next_focus(order: &[Target], focus: Option<Target>) -> Option<Target> {
    let at = focus.and_then(|f| order.iter().position(|t| *t == f));
    match at {
        Some(i) => order.get((i + 1) % order.len()).copied(),
        None => order.first().copied(),
    }
}

/// The mode row Up or Down goes to from mode row `from`: the neighbour in `order`, none past the ends.
pub fn neighbour_mode(order: &[Target], from: usize, down: bool) -> Option<Target> {
    let modes: Vec<usize> = order
        .iter()
        .filter_map(|t| match t {
            Target::Mode(i) => Some(*i),
            _ => None,
        })
        .collect();
    let at = modes.iter().position(|i| *i == from)?;
    let to = if down {
        at.checked_add(1)?
    } else {
        at.checked_sub(1)?
    };
    modes.get(to).map(|i| Target::Mode(*i))
}

fn close() -> Reply {
    Reply {
        redraw: false,
        close: true,
        timer: TimerRequest::Keep,
    }
}

impl Display {
    /// A key: `Ok(changed)` to go on with the reply built from it, `Err(reply)` to answer at once (close).
    pub(super) fn key(&mut self, vk: u32) -> Result<bool, Reply> {
        match vk {
            VK_ESCAPE => Err(close()),
            VK_TAB => {
                self.focus = next_focus(&focus_order(&self.model), self.focus);
                Ok(true)
            }
            VK_RETURN | VK_SPACE => self.press_focus(),
            _ => Ok(self.arrow(vk)),
        }
    }

    /// Enter or Space on the focused control.
    fn press_focus(&mut self) -> Result<bool, Reply> {
        match self.focus {
            Some(Target::Pill(i)) => Ok(self.toggle_hdr(i)),
            Some(Target::Mode(i)) => self.pick_mode(i).map(|()| false),
            Some(Target::Settings) => Err(self.open_settings()),
            // Enter on a slider does nothing.
            Some(Target::Slider(_)) | None => Ok(false),
        }
    }

    /// The slider keys, and Up and Down over the mode rows. With no focus the keys of a slider go to the first slider
    /// that moves.
    fn arrow(&mut self, vk: u32) -> bool {
        let order = focus_order(&self.model);
        if let Some(Target::Mode(i)) = self.focus {
            let down = vk == VK_DOWN;
            if matches!(vk, VK_UP | VK_DOWN) {
                if let Some(next) = neighbour_mode(&order, i, down) {
                    self.focus = Some(next);
                    return true;
                }
            }
            return false;
        }
        let slider = match self.focus {
            Some(Target::Slider(i)) => Some(i),
            None => order.iter().find_map(|t| match t {
                Target::Slider(i) => Some(*i),
                _ => None,
            }),
            _ => None,
        };
        let Some(i) = slider else {
            return false;
        };
        let Some(Slider::Level(now)) = self.model.displays.get(i).map(|d| d.slider) else {
            return false;
        };
        let Some(percent) = key_target(vk, now) else {
            return false;
        };
        let moved = self.focus != Some(Target::Slider(i));
        self.focus = Some(Target::Slider(i));
        self.set_level(i, percent) || moved
    }
}
