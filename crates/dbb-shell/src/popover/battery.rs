//! The battery popover (docs/visual-design.md 4, M3): the level with its icon and the state under it (charging, on the
//! battery with the time left, plugged in), the effective power mode and the energy saver as two read-only rows, and a
//! "Power settings…" row.
//!
//! Windows has no documented call that sets the power mode (`PowerSetActiveOverlayScheme` is undocumented, and we use
//! no undocumented API), so the mode is shown and "Power settings…" opens the page of the Settings app that changes it
//! (`ms-settings:powersleep`). The mode row is left out until the system told the mode (`dbb_win::power`). The time until
//! the battery is full is not shown: `GetSystemPowerStatus` does not give it (`crate::battery`).
//!
//! The state is read when the popover opens and again on every `external_changed`, which the app calls on every power
//! event. Nothing here polls: the time left is as old as the last event. Keys: Tab, Up and Down focus the settings row,
//! Enter or Space presses it, Escape closes. The boxes ([`Layout`]) and the answers to input are pure and unit-tested; the
//! state and the opener of the settings page are injected.

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::{
    backdrop::Rect,
    glyph::{self, Glyph},
    power::{self as sys, Status},
    text::TextStyle,
};

use super::{
    measure, pin::Pinnable, pin_box, pin_room, plan as plan_of, put_text, IRect, Measurer, VK_DOWN,
    VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB, VK_UP, Z_ICON, Z_PLATE,
};
use crate::battery::{detail, glyph_for, mode_label, saver_label, title};
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};

/// What "Power settings…" opens: the Power and battery page of the Settings app.
pub const POWER_SETTINGS: &str = "ms-settings:powersleep";
const SETTINGS_LABEL: &str = "Power settings…";
const MODE_LABEL: &str = "Power mode";
const SAVER_LABEL: &str = "Energy saver";

// Sizes at 100 % scale, in device pixels [U: taste]; the glass, its radius, its film, the row height and the text sizes
// are the menus'.
const MIN_W: i32 = 280;
const MAX_W: i32 = 380;
/// The block of the level: two lines of text beside the icon.
const CONN_H: i32 = 46;
const CONN_ICON: i32 = 26;
const CONN_GAP: i32 = 10;

/// The widths (device pixels) the layout needs from the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Widths {
    /// The wider of the two lines of the level block.
    pub connection: i32,
    /// "Power mode" and "Energy saver".
    pub label: i32,
    /// The widest value: the mode's name, "On", "Off".
    pub value: i32,
    /// "Power settings…".
    pub action: i32,
}

/// Where everything is, in glass pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub connection: IRect,
    pub separators: [IRect; 2],
    /// `None` until the system told the power mode.
    pub mode: Option<IRect>,
    pub saver: IRect,
    pub settings: IRect,
    /// The pin button, at the right end of the level block.
    pub pin: IRect,
}

impl Layout {
    /// `mode`: the power mode is known, so its row is made.
    pub fn new(dpi: u32, widths: Widths, mode: bool) -> Self {
        let (pad, inset) = (px(style::PAD, dpi), px(style::ROW_PAD_X, dpi));
        let sides = 2 * (pad + inset);
        let conn_min =
            sides + px(CONN_ICON, dpi) + px(CONN_GAP, dpi) + widths.connection + pin_room(dpi);
        let info_min = sides + widths.label + px(style::HINT_GAP, dpi) + widths.value;
        let action_min = sides + widths.action;
        let w = px(MIN_W, dpi)
            .max(conn_min)
            .max(info_min)
            .max(action_min)
            .min(px(MAX_W, dpi).max(px(MIN_W, dpi)));

        let mut y = pad;
        let mut next = |h: i32| {
            let r = IRect {
                x: pad,
                y,
                w: w - 2 * pad,
                h,
            };
            y += h;
            r
        };
        let connection = next(px(CONN_H, dpi));
        let sep1 = next(px(style::SEPARATOR_H, dpi));
        let mode = mode.then(|| next(px(style::ROW_H, dpi)));
        let saver = next(px(style::ROW_H, dpi));
        let sep2 = next(px(style::SEPARATOR_H, dpi));
        let settings = next(px(style::ROW_H, dpi));
        Self {
            w,
            h: y + pad,
            connection,
            separators: [sep1, sep2],
            mode,
            saver,
            settings,
            pin: pin_box(connection, dpi),
        }
    }

    /// Whether a point of the glass is on the one control, the settings row.
    pub fn on_settings(&self, x: i32, y: i32) -> bool {
        self.settings.contains(x, y)
    }
}

// Slots of the window's content model.
const QUAD_PLATE: usize = 0;
const QUAD_ICON: usize = 1;
const QUAD_SEP: usize = 2; // and the next
const IMAGE_ICON: usize = 0;
const TEXT_TITLE: usize = 0;
const TEXT_DETAIL: usize = 1;
const TEXT_MODE_LABEL: usize = 2;
const TEXT_MODE_VALUE: usize = 3;
const TEXT_SAVER_LABEL: usize = 4;
const TEXT_SAVER_VALUE: usize = 5;
const TEXT_SETTINGS: usize = 6;

/// What the popover reads and does outside itself.
#[derive(Clone, Copy)]
struct Hooks {
    read: fn() -> Status,
    /// The bar shows the battery item (`top_bar.battery`); the popover closes when it does not.
    enabled: fn() -> bool,
    open_settings: fn(&'static str),
}

pub struct Battery {
    state: Status,
    layout: Layout,
    anchor: Anchor,
    work: Rect,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    hover: bool,
    focus: bool,
    /// A press went down on the settings row (a click needs the release on it).
    pressed: bool,
    /// The glyph and size the icon's image holds.
    uploaded: Option<(Glyph, u32)>,
    hooks: Hooks,
    measure: Measurer,
}

impl Battery {
    /// The popover under `anchor` on the monitor with work area `work`, showing the system's state now.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        let hooks = Hooks {
            read: sys::status,
            enabled: crate::battery::item_on,
            open_settings: crate::actions::open_target,
        };
        Self::with(anchor, work, dpi, hooks, measure)
    }

    fn with(anchor: Anchor, work: Rect, dpi: u32, hooks: Hooks, measure: Measurer) -> Self {
        let state = (hooks.read)();
        let layout = layout_of(&state, dpi, measure);
        let glass = place::place(
            anchor,
            (layout.w, layout.h),
            work,
            px(style::ANCHOR_GAP, dpi),
        );
        Self {
            state,
            layout,
            anchor,
            work,
            glass,
            dpi,
            hc: style::system_hc(),
            hover: false,
            focus: false,
            pressed: false,
            uploaded: None,
            hooks,
            measure,
        }
    }

    fn on_settings(&self, x: i32, y: i32) -> bool {
        self.layout
            .on_settings(x - self.glass.left, y - self.glass.top)
    }

    /// Opens the page of the Settings app that changes the power mode; the popover closes.
    fn open_settings(&mut self) -> Reply {
        (self.hooks.open_settings)(POWER_SETTINGS);
        Reply {
            redraw: false,
            close: true,
            timer: TimerRequest::Keep,
        }
    }

    /// Reads the system again. The size follows the text and the mode row.
    fn reread(&mut self) -> Reply {
        let new = (self.hooks.read)();
        if !(self.hooks.enabled)() || glyph_for(&new).is_none() {
            // The setting went off, or the battery went away (or its level is not known any more): the item is gone, so is
            // the popover.
            return Reply {
                redraw: false,
                close: true,
                timer: TimerRequest::Keep,
            };
        }
        if new == self.state {
            return Reply::IDLE;
        }
        self.state = new;
        let layout = layout_of(&self.state, self.dpi, self.measure);
        if layout != self.layout {
            self.layout = layout;
            self.glass = place::place(
                self.anchor,
                (self.layout.w, self.layout.h),
                self.work,
                px(style::ANCHOR_GAP, self.dpi),
            );
            self.hover = false;
            self.pressed = false;
        }
        Reply {
            redraw: true,
            close: false,
            timer: TimerRequest::Keep,
        }
    }

    /// Uploads the battery glyph when it (or the size) changed.
    fn set_glyphs(&mut self, win: &mut GlassWindow) {
        let Some(g) = glyph_for(&self.state) else {
            return;
        };
        let want = (g, px(CONN_ICON, self.dpi).max(1) as u32);
        if self.uploaded == Some(want) {
            return;
        }
        if let Some(img) = glyph::rasterize(want.0, want.1) {
            match win.set_image(IMAGE_ICON, &img.rgba, want.1, want.1, Alpha::Straight) {
                Ok(()) => self.uploaded = Some(want),
                Err(e) => log::warn!("battery popover: glyph {:?}: {e}", want.0),
            }
        }
    }
}

/// The text styles of the popover: the rows' label and the small dim line.
fn styles(dpi: u32) -> (TextStyle, TextStyle) {
    let s = style::styles(dpi);
    (s.label, s.hint)
}

/// The text of the mode row's value, when the mode is known.
fn mode_text(state: &Status) -> Option<&'static str> {
    state.mode.map(mode_label)
}

fn layout_of(state: &Status, dpi: u32, measure: Measurer) -> Layout {
    let (label, hint) = styles(dpi);
    let widths = Widths {
        connection: measure(&title(state), &label)
            .0
            .max(measure(&detail(state), &hint).0),
        label: measure(MODE_LABEL, &label)
            .0
            .max(measure(SAVER_LABEL, &label).0),
        // "On" and "Off" are both counted: the popover does not change its width when the energy saver toggles.
        value: [saver_label(true), saver_label(false)]
            .into_iter()
            .chain(mode_text(state))
            .map(|t| measure(t, &label).0)
            .max()
            .unwrap_or(0),
        action: measure(SETTINGS_LABEL, &label).0,
    };
    Layout::new(dpi, widths, state.mode.is_some())
}

impl Content for Battery {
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
        let dpi = self.dpi;
        let pal = style::palette(look, &self.hc);
        let origin = [glass.x, glass.y];
        win.set_glass(0, glass, px(style::RADIUS, dpi) as f32);
        self.set_glyphs(win);
        let l = &self.layout;
        let measure = self.measure;
        let (label, hint) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let solid =
            |z: i32, rect: RectF, radius: f32, fill: [f32; 4], image: Option<usize>| QuadSpec {
                z,
                rect,
                radius,
                fill: Fill::Solid(fill),
                image,
                opacity: 1.0,
            };

        // The plate under the settings row while it is hovered (or, without a hover, focused), stronger while the button
        // is down on it.
        let plated = self.hover || self.focus;
        if plated {
            win.set_quad(
                QUAD_PLATE,
                solid(
                    Z_PLATE,
                    l.settings.shifted(origin),
                    px(style::ROW_RADIUS, dpi) as f32,
                    pal.plate_of(self.pressed),
                    None,
                ),
            );
        } else {
            win.clear_quad(QUAD_PLATE);
        }

        // The level: the battery, the percentage and the state.
        let room = (l.w - 2 * (px(style::PAD, dpi) + px(style::ROW_PAD_X, dpi))).max(1) as u32;
        let c = l.connection;
        let icon = px(CONN_ICON, dpi) as f32;
        if glyph_for(&self.state).is_some() {
            let rect = RectF {
                x: origin[0] + c.x as f32 + inset,
                y: origin[1] + c.y as f32 + (c.h as f32 - icon) / 2.0,
                w: icon,
                h: icon,
            };
            win.set_quad(
                QUAD_ICON,
                solid(Z_ICON, rect, 0.0, pal.text, Some(IMAGE_ICON)),
            );
        } else {
            win.clear_quad(QUAD_ICON);
        }
        let text_x = c.x as f32 + inset + icon + px(CONN_GAP, dpi) as f32;
        let text_room =
            (room as f32 - icon - px(CONN_GAP, dpi) as f32 - pin_room(dpi) as f32).max(1.0) as u32;
        let (label_h, hint_h) = (measure("0", &label).1, measure("0", &hint).1);
        let top = c.y as f32 + (c.h as f32 - (label_h + hint_h) as f32) / 2.0;
        put_text(
            win,
            TEXT_TITLE,
            &title(&self.state),
            label.with_max_width(text_room),
            [origin[0] + text_x, origin[1] + top],
            pal.text,
        );
        put_text(
            win,
            TEXT_DETAIL,
            &detail(&self.state),
            hint.with_max_width(text_room),
            [origin[0] + text_x, origin[1] + top + label_h as f32],
            pal.dim,
        );

        // The separators.
        for (i, sep) in l.separators.iter().enumerate() {
            let line = IRect {
                x: sep.x + inset as i32,
                y: sep.y + sep.h / 2,
                w: sep.w - 2 * inset as i32,
                h: px(1, dpi).max(1),
            };
            win.set_quad(
                QUAD_SEP + i,
                solid(
                    super::Z_MARK,
                    line.shifted(origin),
                    0.0,
                    pal.separator,
                    None,
                ),
            );
        }

        // The two read-only rows: the label on the left, the value dim on the right.
        let row_h = measure("0", &label).1;
        let at = |r: IRect| origin[1] + r.y as f32 + (r.h - row_h) as f32 / 2.0;
        let info = |win: &mut GlassWindow,
                    row: Option<IRect>,
                    (label_slot, value_slot): (usize, usize),
                    name: &str,
                    value: &str| match row {
            Some(r) => {
                put_text(
                    win,
                    label_slot,
                    name,
                    label,
                    [origin[0] + r.x as f32 + inset, at(r)],
                    pal.text,
                );
                let value_w = measure(value, &label).0 as f32;
                put_text(
                    win,
                    value_slot,
                    value,
                    label,
                    [origin[0] + (r.x + r.w) as f32 - inset - value_w, at(r)],
                    pal.dim,
                );
            }
            None => {
                put_text(win, label_slot, "", label, [0.0; 2], pal.dim);
                put_text(win, value_slot, "", label, [0.0; 2], pal.dim);
            }
        };
        info(
            win,
            l.mode,
            (TEXT_MODE_LABEL, TEXT_MODE_VALUE),
            MODE_LABEL,
            mode_text(&self.state).unwrap_or(""),
        );
        info(
            win,
            Some(l.saver),
            (TEXT_SAVER_LABEL, TEXT_SAVER_VALUE),
            SAVER_LABEL,
            saver_label(self.state.energy_saver),
        );

        // The settings row.
        let ink = if plated { pal.plate_text } else { pal.text };
        put_text(
            win,
            TEXT_SETTINGS,
            SETTINGS_LABEL,
            label.with_max_width(room),
            [origin[0] + l.settings.x as f32 + inset, at(l.settings)],
            ink,
        );
    }

    fn event(&mut self, event: Event) -> Reply {
        let mut changed = false;
        match event {
            Event::MouseMove { x, y } => {
                let hit = self.on_settings(x, y);
                if hit != self.hover {
                    self.hover = hit;
                    changed = true;
                }
            }
            Event::MouseDown { x, y, primary } => {
                let before = self.pressed;
                self.pressed = primary && self.on_settings(x, y);
                // The plate takes its pressed colour (or goes back to the hover one: another button went down).
                changed = self.pressed || before;
            }
            Event::MouseUp { x, y, primary } => {
                let pressed = std::mem::take(&mut self.pressed);
                if primary && pressed && self.on_settings(x, y) {
                    return self.open_settings();
                }
                // The pressed plate goes back to the hover one, whatever the button.
                changed = pressed;
            }
            Event::CaptureLost => changed = std::mem::take(&mut self.pressed),
            Event::Key(vk) => match vk {
                VK_ESCAPE => {
                    return Reply {
                        redraw: false,
                        close: true,
                        timer: TimerRequest::Keep,
                    }
                }
                // The settings row is the only control: every walking key lands on it.
                VK_TAB | VK_DOWN | VK_UP => {
                    changed = !self.focus;
                    self.focus = true;
                }
                VK_RETURN | VK_SPACE if self.focus => return self.open_settings(),
                _ => {}
            },
            Event::Char(_) | Event::Timer | Event::Wheel { .. } => {}
        }
        Reply {
            redraw: changed,
            close: false,
            timer: TimerRequest::Keep,
        }
    }

    fn external_changed(&mut self) -> Reply {
        self.reread()
    }

    fn closed(&mut self, _: CloseReason) {}
}

impl Pinnable for Battery {
    fn id(&self) -> &'static str {
        "battery"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }
}

#[cfg(test)]
mod tests;
