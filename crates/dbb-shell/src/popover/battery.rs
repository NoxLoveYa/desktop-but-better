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
mod tests {
    use super::*;
    use dbb_win::power::Mode;
    use std::cell::RefCell;

    thread_local! {
        static SYSTEM: RefCell<Status> = RefCell::new(Status::default());
        static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    }

    /// An injected state: a laptop at `percent` on the battery, with `mode`.
    fn laptop(percent: u8, mode: Option<Mode>) -> Status {
        Status {
            present: true,
            percent: Some(percent),
            ac_online: Some(false),
            seconds_left: Some(11_520),
            mode,
            ..Status::default()
        }
    }

    fn system(state: Status) {
        SYSTEM.with(|s| *s.borrow_mut() = state);
        LOG.with(|l| l.borrow_mut().clear());
        ENABLED.with(|e| e.set(true));
    }

    fn calls() -> Vec<String> {
        LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
    }

    fn read() -> Status {
        SYSTEM.with(|s| s.borrow().clone())
    }

    fn enabled() -> bool {
        ENABLED.with(|e| e.get())
    }

    fn open_settings(page: &'static str) {
        LOG.with(|l| l.borrow_mut().push(format!("open {page}")));
    }

    /// Half an em per character: no GDI (measuring on parallel test threads is not stable).
    fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
        (
            s.chars().count() as i32 * style.px as i32 / 2 + 4,
            style.px as i32 + 5,
        )
    }

    fn work() -> Rect {
        Rect {
            left: 0,
            top: 37,
            right: 1920,
            bottom: 1080 - 85,
        }
    }

    fn popover(state: Status) -> Battery {
        system(state);
        let anchor = Anchor::Below(Rect {
            left: 1640,
            top: 5,
            right: 1700,
            bottom: 32,
        });
        Battery::with(
            anchor,
            work(),
            96,
            Hooks {
                read,
                enabled,
                open_settings,
            },
            fixed_measure,
        )
    }

    fn screen(v: &Battery, r: IRect) -> (i32, i32) {
        let [x, y] = r.centre();
        (v.glass.left + x as i32, v.glass.top + y as i32)
    }

    fn click(v: &mut Battery, r: IRect) -> Reply {
        let (x, y) = screen(v, r);
        v.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        v.event(Event::MouseUp {
            x,
            y,
            primary: true,
        })
    }

    #[test]
    fn the_layout_stacks_level_mode_saver_and_settings() {
        let l = Layout::new(
            96,
            Widths {
                connection: 100,
                label: 80,
                value: 60,
                action: 90,
            },
            true,
        );
        assert_eq!(l.w, MIN_W);
        assert_eq!(l.connection.y, 6);
        let stack = [
            l.connection,
            l.separators[0],
            l.mode.unwrap(),
            l.saver,
            l.separators[1],
            l.settings,
        ];
        for pair in stack.windows(2) {
            assert_eq!(pair[0].y + pair[0].h, pair[1].y, "no gap, no overlap");
        }
        assert!(stack.iter().all(|r| r.x == 6 && r.w == l.w - 12));
        assert_eq!(l.h, l.settings.y + l.settings.h + 6);
        assert_eq!((l.connection.h, l.saver.h), (CONN_H, style::ROW_H));
    }

    #[test]
    fn without_a_known_power_mode_there_is_no_mode_row() {
        let with = Layout::new(96, Widths::default(), true);
        let without = Layout::new(96, Widths::default(), false);
        assert!(without.mode.is_none());
        assert_eq!(with.h, without.h + style::ROW_H);
        assert_eq!(
            without.saver.y,
            without.separators[0].y + without.separators[0].h
        );
    }

    #[test]
    fn a_long_text_widens_the_popover_up_to_the_maximum() {
        let wide = Layout::new(
            96,
            Widths {
                connection: 100,
                label: 120,
                value: 160,
                action: 90,
            },
            true,
        );
        assert!(wide.w > MIN_W && wide.w < MAX_W, "{}", wide.w);
        assert_eq!(
            wide.w,
            2 * (6 + style::ROW_PAD_X) + 120 + style::HINT_GAP + 160
        );
        let huge = Layout::new(
            96,
            Widths {
                connection: 5000,
                label: 5000,
                value: 5000,
                action: 5000,
            },
            true,
        );
        assert_eq!(huge.w, MAX_W);
        assert_eq!(
            Layout::new(
                192,
                Widths {
                    connection: 10_000,
                    label: 0,
                    value: 0,
                    action: 0
                },
                true
            )
            .w,
            2 * MAX_W
        );
    }

    #[test]
    fn the_scale_grows_every_size() {
        let one = Layout::new(
            96,
            Widths {
                connection: 100,
                label: 80,
                value: 60,
                action: 90,
            },
            true,
        );
        let two = Layout::new(
            192,
            Widths {
                connection: 200,
                label: 160,
                value: 120,
                action: 180,
            },
            true,
        );
        assert_eq!((two.w, two.h), (2 * one.w, 2 * one.h));
    }

    #[test]
    fn only_the_settings_row_is_a_control() {
        let l = Layout::new(96, Widths::default(), true);
        let c = |r: IRect| (r.centre()[0] as i32, r.centre()[1] as i32);
        let (x, y) = c(l.settings);
        assert!(l.on_settings(x, y));
        for r in [l.connection, l.mode.unwrap(), l.saver] {
            let (x, y) = c(r);
            assert!(!l.on_settings(x, y), "{r:?} is shown only");
        }
        assert!(!l.on_settings(0, 0));
    }

    #[test]
    fn the_pin_button_ends_the_level_block_and_leaves_its_text_room() {
        for (dpi, connection) in [(96, 100), (96, 5000), (144, 120), (192, 100)] {
            let l = Layout::new(
                dpi,
                Widths {
                    connection,
                    label: 80,
                    value: 60,
                    action: 90,
                },
                true,
            );
            let pin = l.pin;
            assert_eq!(
                (pin.x + pin.w, pin.w),
                (
                    l.connection.x + l.connection.w,
                    px(super::super::PIN_BTN, dpi)
                ),
                "flush right"
            );
            assert!(pin.y >= l.connection.y && pin.y + pin.h <= l.connection.y + l.connection.h);
            // The text starts after the icon and is `connection` wide while the popover is not at its maximum.
            let text_x =
                l.connection.x + px(style::ROW_PAD_X, dpi) + px(CONN_ICON, dpi) + px(CONN_GAP, dpi);
            if l.w < px(MAX_W, dpi) {
                assert!(
                    text_x + connection <= pin.x,
                    "{text_x} + {connection} reaches {pin:?}"
                );
            }
            let [x, y] = pin.centre();
            assert!(!l.on_settings(x as i32, y as i32));
        }
    }

    #[test]
    fn a_click_on_the_pin_pins_and_a_pinned_popover_stays_open_when_the_settings_row_opens_the_page(
    ) {
        let v = popover(laptop(83, Some(Mode::Balanced)));
        let (pin_at, row_at) = (screen(&v, v.layout.pin), screen(&v, v.layout.settings));
        let mut p = super::super::pin::Pin::new(v, false);
        p.event(Event::MouseDown {
            x: pin_at.0,
            y: pin_at.1,
            primary: true,
        });
        p.event(Event::MouseUp {
            x: pin_at.0,
            y: pin_at.1,
            primary: true,
        });
        assert_eq!(p.take_pin_request(), Some(true));
        assert!(calls().is_empty());
        p.event(Event::MouseDown {
            x: row_at.0,
            y: row_at.1,
            primary: true,
        });
        let r = p.event(Event::MouseUp {
            x: row_at.0,
            y: row_at.1,
            primary: true,
        });
        assert_eq!(calls(), ["open ms-settings:powersleep"]);
        assert!(!r.close, "pinned: the page opens and the popover stays");
        // The battery going away still closes it.
        system(Status::default());
        assert!(p.external_changed().close);
    }

    #[test]
    fn it_opens_under_its_anchor_and_shows_the_state() {
        let mut v = popover(laptop(83, Some(Mode::Balanced)));
        assert_eq!(v.max_levels(), 1);
        let plans = v.plan();
        assert_eq!((plans.len(), plans[0].glass), (1, v.glass));
        assert_eq!(
            (v.glass.width(), v.glass.height()),
            (v.layout.w, v.layout.h)
        );
        assert!(
            v.glass.right <= work().right,
            "pulled in from the right edge: {:?}",
            v.glass
        );
        assert_eq!(v.glass.top, 32 + style::ANCHOR_GAP);
        assert_eq!(
            (title(&v.state), detail(&v.state)),
            (
                "83%".to_string(),
                "On battery · 3 h 12 min left".to_string()
            )
        );
        assert_eq!(v.state.mode.map(mode_label), Some("Balanced"));
    }

    #[test]
    fn the_settings_row_opens_the_power_page_and_closes() {
        let mut v = popover(laptop(83, Some(Mode::Balanced)));
        let row = v.layout.settings;
        let r = click(&mut v, row);
        assert!(r.close);
        assert_eq!(calls(), ["open ms-settings:powersleep"]);
        assert_eq!(POWER_SETTINGS, "ms-settings:powersleep");
    }

    #[test]
    fn a_press_alone_or_a_release_elsewhere_or_the_secondary_button_does_not_click() {
        let mut v = popover(laptop(83, Some(Mode::Balanced)));
        let (x, y) = screen(&v, v.layout.settings);
        v.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        assert!(calls().is_empty(), "the click is the release");
        assert!(
            !v.event(Event::MouseUp {
                x: v.glass.left,
                y: v.glass.top,
                primary: true
            })
            .close,
            "released elsewhere"
        );
        v.event(Event::MouseDown {
            x,
            y,
            primary: false,
        });
        assert!(
            !v.event(Event::MouseUp {
                x,
                y,
                primary: false
            })
            .close
        );
        // A release that did not follow a press on the row does nothing either.
        assert!(
            !v.event(Event::MouseUp {
                x,
                y,
                primary: true
            })
            .close
        );
        assert!(calls().is_empty());
    }

    #[test]
    fn a_press_asks_for_the_pressed_plate_and_a_release_elsewhere_clears_it() {
        let mut v = popover(laptop(83, None));
        let (x, y) = screen(&v, v.layout.settings);
        v.event(Event::MouseMove { x, y });
        assert!(
            v.event(Event::MouseDown {
                x,
                y,
                primary: true
            })
            .redraw
        );
        assert!(v.pressed);
        let r = v.event(Event::MouseUp {
            x: v.glass.left + 1,
            y: v.glass.top + 1,
            primary: true,
        });
        assert!(r.redraw && !r.close);
        assert!(!v.pressed && calls().is_empty());
        assert!(
            !v.event(Event::MouseDown {
                x,
                y,
                primary: false
            })
            .redraw,
            "a secondary button draws nothing"
        );
    }

    #[test]
    fn a_press_never_stays_drawn_after_any_button_up_or_a_lost_capture() {
        let mut v = popover(laptop(83, None));
        let (x, y) = screen(&v, v.layout.settings);
        v.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        let r = v.event(Event::MouseUp {
            x,
            y,
            primary: false,
        });
        assert!(
            r.redraw && !r.close && !v.pressed,
            "the other button's release clears the plate"
        );
        v.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        assert!(v.event(Event::CaptureLost).redraw);
        assert!(!v.pressed && calls().is_empty());
        assert!(!v.event(Event::CaptureLost).redraw);
    }

    #[test]
    fn it_is_centred_under_a_centred_anchor() {
        system(laptop(83, None));
        let item = Rect {
            left: 900,
            top: 5,
            right: 960,
            bottom: 32,
        };
        let v = Battery::with(
            Anchor::BelowCentred(item),
            work(),
            96,
            Hooks {
                read,
                enabled,
                open_settings,
            },
            fixed_measure,
        );
        assert_eq!(v.glass.left + v.glass.right, item.left + item.right);
    }

    #[test]
    fn the_shown_rows_are_not_clickable() {
        let mut v = popover(laptop(83, Some(Mode::Balanced)));
        for row in [v.layout.connection, v.layout.mode.unwrap(), v.layout.saver] {
            let r = click(&mut v, row);
            assert!(!r.close && !r.redraw, "{row:?}");
        }
        assert!(calls().is_empty(), "the power mode cannot be set from here");
    }

    #[test]
    fn the_keys_focus_the_settings_row_press_it_and_escape_closes() {
        let mut v = popover(laptop(83, None));
        assert!(
            !v.event(Event::Key(VK_RETURN)).close,
            "nothing has the focus"
        );
        assert!(v.event(Event::Key(VK_TAB)).redraw);
        assert!(v.focus);
        assert!(!v.event(Event::Key(VK_DOWN)).redraw, "already focused");
        assert!(v.event(Event::Key(VK_RETURN)).close);
        assert_eq!(calls(), ["open ms-settings:powersleep"]);
        v.event(Event::Key(VK_UP));
        assert!(v.event(Event::Key(VK_SPACE)).close);
        assert!(v.event(Event::Key(VK_ESCAPE)).close);
        let r = v.event(Event::Key(0x41));
        assert!(!r.close && !r.redraw);
    }

    #[test]
    fn hover_marks_the_settings_row_and_leaving_clears_it() {
        let mut v = popover(laptop(83, None));
        let (x, y) = screen(&v, v.layout.settings);
        assert!(v.event(Event::MouseMove { x, y }).redraw);
        assert!(v.hover);
        assert!(
            !v.event(Event::MouseMove { x, y }).redraw,
            "the same place again"
        );
        assert!(
            v.event(Event::MouseMove {
                x: v.glass.left + 1,
                y: v.glass.top + 1
            })
            .redraw
        );
        assert!(!v.hover);
    }

    #[test]
    fn a_change_outside_is_read_and_drawn() {
        let mut v = popover(laptop(83, Some(Mode::Balanced)));
        assert_eq!(v.external_changed(), Reply::IDLE, "nothing changed");
        system(Status {
            energy_saver: true,
            charging: true,
            ac_online: Some(true),
            ..laptop(84, Some(Mode::Balanced))
        });
        let size = (v.layout.w, v.layout.h);
        let r = v.external_changed();
        assert!(r.redraw && !r.close);
        assert_eq!(
            (v.state.percent, v.state.charging, v.state.energy_saver),
            (Some(84), true, true)
        );
        assert_eq!(
            (v.layout.w, v.layout.h),
            size,
            "the same rows: the same size"
        );
        assert_eq!(detail(&v.state), "Charging");
    }

    #[test]
    fn the_mode_row_appears_when_the_system_tells_the_mode() {
        let mut v = popover(laptop(83, None));
        let before = v.layout.h;
        assert!(v.layout.mode.is_none());
        system(laptop(83, Some(Mode::HighPerformance)));
        assert!(v.external_changed().redraw);
        assert!(v.layout.mode.is_some());
        assert_eq!(v.layout.h, before + style::ROW_H);
        assert_eq!(
            (v.glass.width(), v.glass.height()),
            (v.layout.w, v.layout.h),
            "placed again at the new size"
        );
        assert_eq!(v.glass.top, 32 + style::ANCHOR_GAP);
    }

    #[test]
    fn the_energy_saver_toggling_does_not_change_the_size() {
        let mut v = popover(laptop(83, Some(Mode::Balanced)));
        let size = (v.layout.w, v.layout.h);
        system(Status {
            energy_saver: true,
            ..laptop(83, Some(Mode::Balanced))
        });
        let r = v.external_changed();
        assert!(r.redraw);
        assert_eq!((v.layout.w, v.layout.h), size);
    }

    #[test]
    fn turning_the_item_off_closes_the_popover() {
        let mut v = popover(laptop(83, None));
        assert!(!v.external_changed().close);
        ENABLED.with(|e| e.set(false));
        assert!(
            v.external_changed().close,
            "the battery is there, the setting is off"
        );
    }

    #[test]
    fn a_battery_that_goes_away_closes_the_popover() {
        let mut v = popover(laptop(83, None));
        system(Status::default());
        assert!(v.external_changed().close);
        // A level the system does not know any more hides the bar item too.
        let mut v = popover(laptop(83, None));
        system(Status {
            percent: None,
            ..laptop(83, None)
        });
        assert!(v.external_changed().close);
    }
}
