//! The Bluetooth popover (`docs/status-items-extra.md` 5.7): the radio's switch, up to eight paired devices (connected
//! first, then by name) with their state and battery, and a "Bluetooth settings…" row. With the radio off, or with no
//! device paired, one dim line stands where the rows would be.
//!
//! An audio device with an endpoint has a button at the right end of its row: Connect or Disconnect, one click
//! (`dbb_win::bluetooth::connect`); the row says "Connecting…" until the worker reports the result, and after a failure
//! the button reads "Settings…" and opens the Bluetooth page of the Settings app. Any other device (a mouse, a keyboard, a
//! phone) has no call to connect it: a click on its row opens that page.
//!
//! The switch shows a press at once (`switch::Switch`) and follows the radio; a refusal snaps it back.
//!
//! While the popover is open the worker reads batteries and audio endpoints (`popover_open` in [`Content::opened`],
//! `popover_closed` in [`Content::closed`]); state changes arrive through `external_changed`.
//!
//! Keys: Up and Down (or Tab) walk the switch, the buttons and the settings row, Enter or Space presses the one that has the
//! focus, Escape closes.

use dbb_glass::RectF;
use dbb_win::{
    backdrop::Rect,
    bluetooth::{self as sys, State},
    glyph::Glyph,
    text::TextStyle,
};

use super::{
    measure, pin::Pinnable, plan as plan_of, IRect, Measurer, VK_DOWN, VK_ESCAPE, VK_RETURN,
    VK_SPACE, VK_TAB, VK_UP,
};
use crate::bluetooth::{
    button_of, capped, detail, device_label, switch_enabled, Button, MAX_ROWS, SETTINGS_PAGE,
};
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};

const TITLE: &str = "Bluetooth";
const SETTINGS_LABEL: &str = "Bluetooth settings…";

// Sizes at 100 % scale, in device pixels [U: taste]; the glass, its radius, its film, the row height and the text sizes
// are the menus'.
const MIN_W: i32 = 300;
const MAX_W: i32 = 380;
/// A device row: the name and, under it, how the device is.
const DEVICE_H: i32 = 44;
const BUTTON_H: i32 = 22;
/// The room left and right of a button's text.
const BUTTON_PAD: i32 = 10;

mod layout;
mod paint;
mod switch;

use layout::step_focus;
pub use layout::{Layout, Target, Widths};
use switch::Switch;

// Slots of the window's content model.
const QUAD_PLATE: usize = 0;
const QUAD_SEP: usize = 1; // and the next
const QUAD_TRACK: usize = 3;
const QUAD_KNOB: usize = 4;
const QUAD_ICON: usize = 5; // MAX_ROWS slots
const QUAD_BUTTON: usize = QUAD_ICON + MAX_ROWS; // MAX_ROWS slots
const IMAGE_ICON: usize = 0; // MAX_ROWS slots
const TEXT_TITLE: usize = 0;
const TEXT_STATUS: usize = 1;
const TEXT_SETTINGS: usize = 2;
const TEXT_NAME: usize = 3; // MAX_ROWS slots
const TEXT_DETAIL: usize = TEXT_NAME + MAX_ROWS; // MAX_ROWS slots
const TEXT_BUTTON: usize = TEXT_DETAIL + MAX_ROWS; // MAX_ROWS slots

/// What the popover reads and does outside itself.
#[derive(Clone, Copy)]
struct Hooks {
    read: fn() -> State,
    /// `false`: the request was not taken (the worker does not run).
    set_radio: fn(bool) -> bool,
    connect: fn(&str) -> bool,
    disconnect: fn(&str) -> bool,
    open_settings: fn(&str),
    /// The popover is on screen: batteries and audio endpoints are read.
    open: fn(),
    /// The popover is gone.
    close: fn(),
}

pub struct Bluetooth {
    state: State,
    layout: Layout,
    anchor: Anchor,
    work: Rect,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    switch: Switch,
    /// Devices a connect or disconnect failed for, with whether they were connected then: their button leads to the
    /// Settings app until their connection changes.
    failed: Vec<(String, bool)>,
    hover: Option<Target>,
    focus: Option<Target>,
    /// The target a press went down on, and the device it was on (a click needs the release on the same one).
    pressed: Option<(Target, Option<String>)>,
    /// The glyph and size each device's image slot holds.
    uploaded: [Option<(Glyph, u32)>; MAX_ROWS],
    hooks: Hooks,
    measure: Measurer,
}

impl Bluetooth {
    /// The popover under `anchor` on the monitor with work area `work`, showing the worker's state now.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        let hooks = Hooks {
            read: sys::state,
            set_radio: sys::set_radio,
            connect: sys::connect,
            disconnect: sys::disconnect,
            open_settings: crate::actions::open_target,
            open: || {
                sys::popover_open();
            },
            close: || {
                sys::popover_closed();
            },
        };
        Self::with(anchor, work, dpi, hooks, measure)
    }

    fn with(anchor: Anchor, work: Rect, dpi: u32, hooks: Hooks, measure: Measurer) -> Self {
        let state = capped((hooks.read)());
        let layout = layout_of(&state, &[], dpi, measure);
        let glass = place::place(
            anchor,
            (layout.w, layout.h),
            work,
            px(style::ANCHOR_GAP, dpi),
        );
        Self {
            switch: Switch::new(&state),
            state,
            layout,
            anchor,
            work,
            glass,
            dpi,
            hc: style::system_hc(),
            failed: Vec::new(),
            hover: None,
            focus: None,
            pressed: None,
            uploaded: [None; MAX_ROWS],
            hooks,
            measure,
        }
    }

    fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        let devices = &self.state.devices;
        self.layout.target_at(
            x - self.glass.left,
            y - self.glass.top,
            switch_enabled(&self.state),
            |i| devices.get(i).is_some_and(|d| !d.audio),
        )
    }

    /// The button of device `i`, as its row shows it now.
    fn button(&self, i: usize) -> Option<Button> {
        let d = self.state.devices.get(i)?;
        button_of(d, self.failed_before(&d.id))
    }

    fn failed_before(&self, id: &str) -> bool {
        self.failed.iter().any(|(f, _)| f == id)
    }

    /// The device a target is on, independent of the row it is on (the list can be re-sorted between a press and its
    /// release).
    fn device_of(&self, t: Target) -> Option<String> {
        match t {
            Target::Row(i) | Target::Button(i) => self.state.devices.get(i).map(|d| d.id.clone()),
            Target::Switch | Target::Settings => None,
        }
    }

    /// Where `t`'s device is now: the target in the new rows, or `None` when it is gone (or has no such control any more).
    fn follow(&self, t: Target, id: Option<&str>) -> Option<Target> {
        let at = |id: &str| self.state.devices.iter().position(|d| d.id == id);
        match (t, id) {
            (Target::Switch, _) => switch_enabled(&self.state).then_some(t),
            (Target::Settings, _) => Some(t),
            (Target::Button(_), Some(id)) => at(id)
                .filter(|i| self.layout.buttons[*i].is_some())
                .map(Target::Button),
            (Target::Row(_), Some(id)) => at(id)
                .filter(|i| !self.state.devices[*i].audio)
                .map(Target::Row),
            _ => None,
        }
    }

    /// Presses `t`: the switch asks the radio (and shows it), a button asks the device, anything else opens the Settings app
    /// and closes the popover.
    fn activate(&mut self, t: Target) -> Reply {
        let mut reply = Reply {
            redraw: true,
            ..Reply::IDLE
        };
        match t {
            Target::Switch => {
                let want = self.switch.press(&self.state);
                if !(self.hooks.set_radio)(want) {
                    self.switch.undo();
                }
            }
            Target::Button(i) => match (self.button(i), self.state.devices.get(i)) {
                (Some(Button::Settings), _) => reply = self.open_settings(),
                (Some(b), Some(d)) => {
                    let (id, connected) = (d.id.clone(), d.connected);
                    let taken = match b {
                        Button::Disconnect => (self.hooks.disconnect)(&id),
                        _ => (self.hooks.connect)(&id),
                    };
                    if !taken {
                        self.failed.push((id, connected));
                        self.relayout();
                    }
                }
                _ => reply = Reply::IDLE,
            },
            Target::Row(_) | Target::Settings => reply = self.open_settings(),
        }
        reply
    }

    fn open_settings(&self) -> Reply {
        (self.hooks.open_settings)(SETTINGS_PAGE);
        Reply {
            close: true,
            ..Reply::IDLE
        }
    }

    /// The boxes and the glass for the state and the failures known now. Returns `true` when they changed.
    fn relayout(&mut self) -> bool {
        let layout = layout_of(&self.state, &self.failed, self.dpi, self.measure);
        if layout == self.layout {
            return false;
        }
        self.layout = layout;
        self.glass = place::place(
            self.anchor,
            (self.layout.w, self.layout.h),
            self.work,
            px(style::ANCHOR_GAP, self.dpi),
        );
        self.hover = None;
        true
    }

    /// Forgets the failures of devices that are gone or whose connection changed, and notes the ones that just failed.
    fn note_failures(&mut self, new: &State) {
        for d in new.devices.iter().filter(|d| d.link == sys::Link::Failed) {
            if !self.failed_before(&d.id) {
                self.failed.push((d.id.clone(), d.connected));
            }
        }
        self.failed.retain(|(id, was)| {
            new.devices
                .iter()
                .any(|d| d.id == *id && d.connected == *was)
        });
    }

    /// Reads the system again. The size follows the text and the number of rows.
    fn reread(&mut self) -> Reply {
        let new = capped((self.hooks.read)());
        if !new.available {
            // The Bluetooth adapter is gone: nothing left to show.
            return Reply {
                close: true,
                ..Reply::IDLE
            };
        }
        let failed_before = self.failed.clone();
        self.note_failures(&new);
        let wish_changed = self.switch.sync(&new);
        if new == self.state && !wish_changed && failed_before == self.failed {
            return Reply::IDLE;
        }
        let focus = self.focus.map(|t| (t, self.device_of(t)));
        let pressed = self.pressed.as_ref().map(|(t, id)| (*t, id.clone()));
        self.state = new;
        if self.relayout() {
            self.pressed = None;
        }
        self.focus = focus.and_then(|(t, id)| self.follow(t, id.as_deref()));
        if let Some((t, id)) = pressed {
            if self.pressed.is_some() && self.follow(t, id.as_deref()).is_none() {
                self.pressed = None;
            }
        }
        Reply {
            redraw: true,
            ..Reply::IDLE
        }
    }

    /// A mouse event. Returns the reply when it clicked something, else whether anything to redraw changed.
    fn mouse(&mut self, event: Event) -> Result<bool, Reply> {
        let mut changed = false;
        match event {
            Event::MouseMove { x, y } => {
                let hit = self.target_at(x, y);
                if hit != self.hover {
                    self.hover = hit;
                    changed = true;
                }
            }
            Event::MouseDown { x, y, primary } => {
                let before = self.pressed.is_some();
                self.pressed = self
                    .target_at(x, y)
                    .filter(|_| primary)
                    .map(|t| (t, self.device_of(t)));
                changed |= self.pressed.is_some() || before;
            }
            Event::MouseUp { x, y, primary } => {
                if let Some((pressed, id)) = self.pressed.take() {
                    changed = true;
                    let up = self.target_at(x, y);
                    if primary && up == Some(pressed) && up.and_then(|t| self.device_of(t)) == id {
                        return Err(self.activate(pressed));
                    }
                }
            }
            Event::CaptureLost => changed |= self.pressed.take().is_some(),
            _ => {}
        }
        Ok(changed)
    }

    /// A key: Escape closes; Tab and the arrows move the focus; Enter and Space press it.
    fn key(&mut self, vk: u32) -> Reply {
        match vk {
            VK_ESCAPE => {
                return Reply {
                    close: true,
                    ..Reply::IDLE
                }
            }
            VK_TAB | VK_DOWN | VK_UP => {
                let step = if vk == VK_UP { -1 } else { 1 };
                let order = self.layout.order(switch_enabled(&self.state));
                let next = step_focus(&order, self.focus, step);
                if next != self.focus {
                    self.focus = next;
                    return Reply {
                        redraw: true,
                        ..Reply::IDLE
                    };
                }
            }
            VK_RETURN | VK_SPACE => {
                if let Some(t) = self.focus {
                    return self.activate(t);
                }
            }
            _ => {}
        }
        Reply::IDLE
    }
}

/// The text styles of the popover: the rows' label and the small dim line.
fn styles(dpi: u32) -> (TextStyle, TextStyle) {
    let s = style::styles(dpi);
    (s.label, s.hint)
}

/// The layout for `state`; `failed`: the devices whose button leads to the Settings app.
fn layout_of(state: &State, failed: &[(String, bool)], dpi: u32, measure: Measurer) -> Layout {
    let (label, hint) = styles(dpi);
    let buttons: Vec<bool> = state
        .devices
        .iter()
        .map(|d| button_of(d, failed.iter().any(|(id, _)| *id == d.id)).is_some())
        .collect();
    let widest_button = Button::ALL
        .iter()
        .map(|b| measure(b.label(), &hint).0)
        .max()
        .unwrap_or(0)
        + 2 * px(BUTTON_PAD, dpi);
    let widths = Widths {
        title: measure(TITLE, &label).0,
        name: state
            .devices
            .iter()
            .map(|d| {
                measure(&device_label(d), &label)
                    .0
                    .max(measure(&detail(d), &hint).0)
            })
            .max()
            .unwrap_or(0),
        button: if buttons.contains(&true) {
            widest_button
        } else {
            0
        },
        action: measure(SETTINGS_LABEL, &label).0,
    };
    Layout::new(
        dpi,
        widths,
        &buttons,
        crate::bluetooth::status_line(state).is_some(),
    )
}

impl Content for Bluetooth {
    fn max_levels(&self) -> usize {
        1
    }

    fn plan(&mut self) -> Vec<Plan> {
        vec![plan_of(self.glass, self.dpi)]
    }

    fn paint(&mut self, level: usize, win: &mut GlassWindow, glass: RectF, look: &Look) {
        if level != 0 {
            return;
        }
        let pal = style::palette(look, &self.hc);
        let origin = [glass.x, glass.y];
        win.set_glass(0, glass, px(style::RADIUS, self.dpi) as f32);
        self.set_glyphs(win);
        let plated = self.paint_plate(win, origin, &pal);
        self.paint_header(win, origin, (look, &pal));
        self.paint_separators(win, origin, &pal);
        self.paint_body(win, origin, &pal, plated);
        self.paint_settings(win, origin, &pal, plated);
    }

    fn event(&mut self, event: Event) -> Reply {
        let changed = match event {
            Event::Key(vk) => return self.key(vk),
            _ => match self.mouse(event) {
                Ok(changed) => changed,
                Err(reply) => return reply,
            },
        };
        Reply {
            redraw: changed,
            ..Reply::IDLE
        }
    }

    fn external_changed(&mut self) -> Reply {
        self.reread()
    }

    fn opened(&mut self) -> TimerRequest {
        // Batteries, audio endpoints and connect attempts are read from now until the popover closes.
        (self.hooks.open)();
        TimerRequest::Keep
    }

    fn closed(&mut self, _: CloseReason) {
        (self.hooks.close)();
    }
}

impl Pinnable for Bluetooth {
    fn id(&self) -> &'static str {
        "bluetooth"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }
}

#[cfg(test)]
mod tests;
