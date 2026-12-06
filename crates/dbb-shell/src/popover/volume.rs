//! The volume popover (docs/visual-design.md 4, M3): a mute button, a slider with the level in percent, the list of
//! output devices (the default one checked) and a "Sound settings…" row.
//!
//! Windows lets a program switch the default output device only through the undocumented `IPolicyConfig`; we do not use
//! it. The list shows what the system has and which device is the default, and "Sound settings…" opens
//! `ms-settings:sound`, where the user switches.
//!
//! The slider answers a press anywhere on its band and a drag (the popup host captures the mouse, so the drag goes on
//! outside the popover too), and the keys: arrows 2 %, Page Up and Down 10 %, Home 0 %, End 100 %. M mutes. Tab walks
//! the slider, the mute button and the settings row; Enter or Space presses the one that has the focus. The wheel over
//! the popover moves the slider by 2 % a notch (as over the bar item). The state comes
//! from `dbb_win::audio` (read when the popover opens and again on every `external_changed`, which the app calls when
//! the audio worker reports a change); what the popover changes goes through the injected `set_volume` and `set_muted`.
//!
//! The boxes ([`Layout`]), the slider maths and the answers to input are pure and unit-tested; the state, the setters and
//! the opener of the settings page are injected.

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::{
    audio::{self, State},
    backdrop::Rect,
    glyph::{self, Glyph},
    text::TextStyle,
};

use super::{
    accent, measure, pin::Pinnable, pin_box, pin_room, plan as plan_of, put_text, IRect, Measurer,
    VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE,
    VK_TAB, VK_UP, Z_ICON, Z_MARK, Z_PLATE,
};
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, faded, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};
use crate::volume::{glyph_for, stepped, Wheel};

/// What the "Sound settings…" row opens: the Sound page of the Settings app.
pub const SOUND_SETTINGS: &str = "ms-settings:sound";
const SETTINGS_LABEL: &str = "Sound settings…";
const HEADER: &str = "Output";
const NO_DEVICE: &str = "No output device";
/// The widest text the percent box has to hold.
const PERCENT_WIDEST: &str = "100%";

// Sizes at 100 % scale, in device pixels [U: taste]; the glass, its radius, its film, the row height and the text
// sizes are the menus'.
const MIN_W: i32 = 280;
const MAX_W: i32 = 380;
const SLIDER_ROW_H: i32 = 44;
/// The mute button: a square plate with the speaker in it.
const MUTE_BTN: i32 = 30;
const MUTE_ICON: i32 = 20;
const MUTE_INSET: i32 = 4;
const GAP: i32 = 8;
/// The slider's least width when the other rows are narrow.
const TRACK_MIN_W: i32 = 130;
const TRACK_H: i32 = 4;
const THUMB: i32 = 16;
/// More devices than this are left out (the popover would not fit a small screen).
pub const MAX_DEVICES: usize = 8;
const KEY_STEP: i32 = 2;
const PAGE_STEP: i32 = 10;

/// What the user can point at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The slider's band: the whole row between the mute button and the percent.
    Track,
    Mute,
    Settings,
    /// An output device's row: it lights under the pointer (and does nothing when clicked).
    Device(usize),
}

/// The widths (device pixels) the layout needs from the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Widths {
    /// "100%".
    pub percent: i32,
    /// The widest device name.
    pub device: i32,
    /// "Sound settings…".
    pub action: i32,
}

/// Where everything is, in glass pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub mute: IRect,
    /// The hit area of the slider.
    pub band: IRect,
    /// The track itself (a thin bar in the middle of the band); the thumb's centre travels from its left to its right
    /// edge.
    pub track: IRect,
    pub percent: IRect,
    pub separators: [IRect; 2],
    pub header: IRect,
    /// One row per device (at least one row: "No output device").
    pub devices: Vec<IRect>,
    pub settings: IRect,
    /// The pin button, at the right end of the slider row, after the level.
    pub pin: IRect,
}

impl Layout {
    /// `rows`: how many device rows (at least one is made).
    pub fn new(dpi: u32, widths: Widths, rows: usize) -> Self {
        let (pad, inset) = (px(style::PAD, dpi), px(style::ROW_PAD_X, dpi));
        let (btn, gap, thumb) = (px(MUTE_BTN, dpi), px(GAP, dpi), px(THUMB, dpi));
        let slider_min = pad
            + px(MUTE_INSET, dpi)
            + btn
            + gap
            + px(TRACK_MIN_W, dpi)
            + gap
            + widths.percent
            + pin_room(dpi)
            + pad;
        let rows_min = 2 * (pad + inset)
            + (px(style::ICON, dpi) + px(style::ICON_GAP, dpi) + widths.device).max(widths.action);
        let w = px(MIN_W, dpi)
            .max(slider_min)
            .max(rows_min)
            .min(px(MAX_W, dpi).max(slider_min));

        let mut y = pad;
        let slider_h = px(SLIDER_ROW_H, dpi);
        let mute = IRect {
            x: pad + px(MUTE_INSET, dpi),
            y: y + (slider_h - btn) / 2,
            w: btn,
            h: btn,
        };
        let pin = pin_box(
            IRect {
                x: pad,
                y,
                w: w - 2 * pad,
                h: slider_h,
            },
            dpi,
        );
        let percent = IRect {
            x: pin.x - px(super::PIN_GAP, dpi) - widths.percent,
            y,
            w: widths.percent,
            h: slider_h,
        };
        let band = IRect {
            x: mute.x + mute.w + gap,
            y,
            w: (percent.x - gap - (mute.x + mute.w + gap)).max(1),
            h: slider_h,
        };
        let track_h = px(TRACK_H, dpi).max(1);
        let track = IRect {
            x: band.x + thumb / 2,
            y: y + (slider_h - track_h) / 2,
            w: (band.w - thumb).max(1),
            h: track_h,
        };
        y += slider_h;

        let row = |y: i32, h: i32| IRect {
            x: pad,
            y,
            w: w - 2 * pad,
            h,
        };
        let mut next = |h: i32| {
            let r = row(y, h);
            y += h;
            r
        };
        let sep1 = next(px(style::SEPARATOR_H, dpi));
        let header = next(px(style::HEADER_H, dpi));
        let devices: Vec<IRect> = (0..rows.max(1))
            .map(|_| next(px(style::ROW_H, dpi)))
            .collect();
        let sep2 = next(px(style::SEPARATOR_H, dpi));
        let settings = next(px(style::ROW_H, dpi));
        Self {
            w,
            h: y + pad,
            mute,
            band,
            track,
            percent,
            separators: [sep1, sep2],
            header,
            devices,
            settings,
            pin,
        }
    }

    /// The control at a point of the glass.
    pub fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        if self.mute.contains(x, y) {
            Some(Target::Mute)
        } else if self.band.contains(x, y) {
            Some(Target::Track)
        } else if self.settings.contains(x, y) {
            Some(Target::Settings)
        } else {
            self.devices
                .iter()
                .position(|r| r.contains(x, y))
                .map(Target::Device)
        }
    }

    pub fn rect(&self, t: Target) -> IRect {
        match t {
            Target::Track => self.band,
            Target::Mute => self.mute,
            Target::Settings => self.settings,
            Target::Device(i) => self.devices.get(i).copied().unwrap_or_default(),
        }
    }
}

// --- the slider maths ---------------------------------------------------------------------------------------------

/// The volume (0.0 to 1.0, in whole percent) for a pointer at glass x `x` on a track from `left` for `width` pixels:
/// the ends and everything beyond them are 0 and 100 %.
pub fn volume_at(x: i32, left: i32, width: i32) -> f32 {
    if width <= 0 {
        return 0.0;
    }
    let fraction = (f64::from(x - left) / f64::from(width)).clamp(0.0, 1.0);
    (fraction * 100.0).round() as f32 / 100.0
}

/// Where the thumb's centre is (glass x) for a volume of `percent` on a track from `left` for `width` pixels.
pub fn thumb_x(percent: u32, left: i32, width: i32) -> f32 {
    left as f32 + width as f32 * percent.min(100) as f32 / 100.0
}

/// The percent a key sets from `percent`: `None` for a key the slider does not use.
pub fn key_target(vk: u32, percent: u32) -> Option<u32> {
    let by = |d: i32| (percent as i32 + d).clamp(0, 100) as u32;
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

/// The thumb's diameter in device pixels: `base`, and a quarter more while the pointer is on the slider or holds it.
pub fn thumb_size(base: i32, raised: bool) -> i32 {
    if raised {
        base + base / 4
    } else {
        base
    }
}

/// Where the keyboard focus goes with Tab: the slider, the mute button, the settings row, round.
fn next_focus(f: Option<Target>) -> Target {
    match f {
        None => Target::Track,
        Some(Target::Track) => Target::Mute,
        Some(Target::Mute) => Target::Settings,
        // A device row is not on the focus ring: Tab from it starts again.
        Some(Target::Settings | Target::Device(_)) => Target::Track,
    }
}

// Slots of the window's content model.
const QUAD_PLATE: usize = 0;
const QUAD_TRACK: usize = 1;
const QUAD_FILL: usize = 2;
const QUAD_THUMB: usize = 3;
const QUAD_MUTE: usize = 4;
const QUAD_SEP: usize = 5; // and the next
const QUAD_CHECK: usize = 10; // MAX_DEVICES slots
const IMAGE_MUTE: usize = 0;
const IMAGE_CHECK: usize = 1;
const TEXT_PERCENT: usize = 0;
const TEXT_HEADER: usize = 1;
const TEXT_SETTINGS: usize = 2;
const TEXT_DEVICE: usize = 3; // MAX_DEVICES slots

/// What the popover reads and does outside itself.
#[derive(Clone, Copy)]
struct Hooks {
    read: fn() -> State,
    set_volume: fn(f32),
    set_muted: fn(bool),
    open_settings: fn(),
}

pub struct Volume {
    state: State,
    layout: Layout,
    anchor: Anchor,
    work: Rect,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    hover: Option<Target>,
    focus: Option<Target>,
    /// The slider is held: moves set the volume.
    dragging: bool,
    /// The target a press went down on (a click needs the release on it).
    pressed: Option<Target>,
    /// The glyph and size the mute button's image holds.
    uploaded: Option<(Glyph, u32)>,
    check_uploaded: bool,
    /// The wheel's added-up delta (the part of a notch that was turned).
    wheel: Wheel,
    hooks: Hooks,
    measure: Measurer,
}

impl Volume {
    /// The popover under `anchor` on the monitor with work area `work`, showing the system's state now.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        let hooks = Hooks {
            read: audio::state,
            set_volume: audio::set_volume,
            set_muted: audio::set_muted,
            open_settings: open_sound_settings,
        };
        Self::with(anchor, work, dpi, hooks, measure)
    }

    fn with(anchor: Anchor, work: Rect, dpi: u32, hooks: Hooks, measure: Measurer) -> Self {
        let state = capped((hooks.read)());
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
            hover: None,
            focus: None,
            dragging: false,
            pressed: None,
            uploaded: None,
            check_uploaded: false,
            wheel: Wheel::default(),
            hooks,
            measure,
        }
    }

    fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        // The placeholder row of "No output device" is no device.
        self.layout
            .target_at(x - self.glass.left, y - self.glass.top)
            .filter(|t| !matches!(t, Target::Device(i) if *i >= self.state.devices.len()))
    }

    /// Sets the volume to `volume` (0.0 to 1.0): the system through the setter, the popover's copy at once. `true` when
    /// the shown state changed.
    fn set_volume(&mut self, volume: f32) -> bool {
        let percent = (volume.clamp(0.0, 1.0) * 100.0).round() as u32;
        let unmutes = volume > 0.0 && self.state.muted;
        if percent == self.state.percent() && !unmutes {
            return false;
        }
        (self.hooks.set_volume)(volume);
        self.state.volume = volume;
        if volume > 0.0 {
            self.state.muted = false;
        }
        true
    }

    fn toggle_mute(&mut self) -> bool {
        self.state.muted = !self.state.muted;
        (self.hooks.set_muted)(self.state.muted);
        true
    }

    fn press_track(&mut self, x: i32) -> bool {
        let t = self.layout.track;
        self.set_volume(volume_at(x - self.glass.left, t.x, t.w))
    }

    /// Reads the system again; `Some(reply)` for what to do. The list of devices changing makes the popover another size.
    fn reread(&mut self) -> Reply {
        let new = capped((self.hooks.read)());
        if !new.available {
            // The last output device went away: there is nothing left to control.
            return Reply {
                redraw: false,
                close: true,
                timer: TimerRequest::Keep,
            };
        }
        if new == self.state {
            return Reply::IDLE;
        }
        let devices_changed = new.devices != self.state.devices;
        self.state = new;
        if devices_changed {
            self.layout = layout_of(&self.state, self.dpi, self.measure);
            self.glass = place::place(
                self.anchor,
                (self.layout.w, self.layout.h),
                self.work,
                px(style::ANCHOR_GAP, self.dpi),
            );
            self.hover = None;
            self.pressed = None;
        }
        Reply {
            redraw: true,
            close: false,
            timer: TimerRequest::Keep,
        }
    }

    /// Uploads the speaker for the level (when it changed) and the check mark (once per window).
    fn set_glyphs(&mut self, win: &mut GlassWindow) {
        let want = (
            glyph_for(self.state.percent(), self.state.muted),
            px(MUTE_ICON, self.dpi).max(1) as u32,
        );
        if self.uploaded != Some(want) {
            if let Some(img) = glyph::rasterize(want.0, want.1) {
                match win.set_image(IMAGE_MUTE, &img.rgba, want.1, want.1, Alpha::Straight) {
                    Ok(()) => self.uploaded = Some(want),
                    Err(e) => log::warn!("volume popover: glyph {:?}: {e}", want.0),
                }
            }
        }
        if !self.check_uploaded {
            let size = px(style::ICON, self.dpi).max(1) as u32;
            if let Some(img) = glyph::rasterize(Glyph::Check, size) {
                match win.set_image(IMAGE_CHECK, &img.rgba, size, size, Alpha::Straight) {
                    Ok(()) => self.check_uploaded = true,
                    Err(e) => log::warn!("volume popover: check mark: {e}"),
                }
            }
        }
    }
}

/// Only the first [`MAX_DEVICES`] devices are shown.
fn capped(mut state: State) -> State {
    state.devices.truncate(MAX_DEVICES);
    state
}

/// The text styles of the popover: the rows' label and the section header.
fn styles(dpi: u32) -> (TextStyle, TextStyle) {
    let s = style::styles(dpi);
    (s.label, s.header)
}

fn layout_of(state: &State, dpi: u32, measure: Measurer) -> Layout {
    let (label, header) = styles(dpi);
    let widths = Widths {
        percent: measure(PERCENT_WIDEST, &label).0,
        device: state
            .devices
            .iter()
            .map(|d| measure(&d.name, &label).0)
            .chain([measure(NO_DEVICE, &label).0])
            .max()
            .unwrap_or(0),
        action: measure(SETTINGS_LABEL, &label)
            .0
            .max(measure(HEADER, &header).0),
    };
    Layout::new(dpi, widths, state.devices.len())
}

fn open_sound_settings() {
    crate::actions::open_target(SOUND_SETTINGS);
}

impl Content for Volume {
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
        let (accent, _) = accent(look, &self.hc);
        let origin = [glass.x, glass.y];
        win.set_glass(0, glass, px(style::RADIUS, dpi) as f32);
        self.set_glyphs(win);
        let l = &self.layout;
        let measure = self.measure;
        let (label, header) = styles(dpi);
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

        // The plate under the hovered (or, without a hover, focused) button or row, stronger while the button is down on
        // it. The slider has none: its thumb grows under the pointer and takes the accent when focused or held.
        let plated = self.hover.or(self.focus).filter(|t| *t != Target::Track);
        match plated {
            Some(t) => {
                let down = self.pressed == Some(t);
                win.set_quad(
                    QUAD_PLATE,
                    solid(
                        Z_PLATE,
                        l.rect(t).shifted(origin),
                        px(style::ROW_RADIUS, dpi) as f32,
                        pal.plate_of(down),
                        None,
                    ),
                );
            }
            None => win.clear_quad(QUAD_PLATE),
        }

        // The mute button's speaker.
        let icon = px(MUTE_ICON, dpi) as f32;
        let c = l.mute.centre();
        let icon_rect = RectF {
            x: origin[0] + c[0] - icon / 2.0,
            y: origin[1] + c[1] - icon / 2.0,
            w: icon,
            h: icon,
        };
        let icon_ink = if plated == Some(Target::Mute) {
            pal.plate_text
        } else {
            pal.text
        };
        win.set_quad(
            QUAD_MUTE,
            solid(Z_ICON, icon_rect, 0.0, icon_ink, Some(IMAGE_MUTE)),
        );

        // The track, its filled part and the thumb.
        let t = l.track;
        let percent = self.state.percent();
        let filled = if self.state.muted { pal.dim } else { accent };
        win.set_quad(
            QUAD_TRACK,
            solid(
                Z_MARK,
                t.shifted(origin),
                t.h as f32 / 2.0,
                faded(pal.text, 0.22),
                None,
            ),
        );
        let cx = thumb_x(percent, t.x, t.w);
        let fill_w = (cx - t.x as f32).max(0.0);
        if fill_w > 0.0 {
            let fill = RectF {
                x: origin[0] + t.x as f32,
                y: origin[1] + t.y as f32,
                w: fill_w,
                h: t.h as f32,
            };
            win.set_quad(
                QUAD_FILL,
                solid(Z_MARK + 1, fill, t.h as f32 / 2.0, filled, None),
            );
        } else {
            win.clear_quad(QUAD_FILL);
        }
        let thumb = thumb_size(
            px(THUMB, dpi),
            self.hover == Some(Target::Track) || self.dragging,
        ) as f32;
        let ty = t.y as f32 + t.h as f32 / 2.0;
        let thumb_rect = RectF {
            x: origin[0] + cx - thumb / 2.0,
            y: origin[1] + ty - thumb / 2.0,
            w: thumb,
            h: thumb,
        };
        let ring = self.focus == Some(Target::Track) || self.dragging;
        let thumb_fill = if ring { accent } else { pal.text };
        win.set_quad(
            QUAD_THUMB,
            solid(Z_ICON, thumb_rect, thumb / 2.0, thumb_fill, None),
        );

        // The level, right-aligned in its box.
        let text = format!("{percent}%");
        let (tw, th) = measure(&text, &label);
        let pr = l.percent;
        put_text(
            win,
            TEXT_PERCENT,
            &text,
            label,
            [
                origin[0] + (pr.x + pr.w - tw) as f32,
                origin[1] + pr.y as f32 + (pr.h - th) as f32 / 2.0,
            ],
            pal.dim,
        );

        // The separators, the header and the devices.
        let room = (l.w - 2 * (px(style::PAD, dpi) + px(style::ROW_PAD_X, dpi))).max(1) as u32;
        for (i, sep) in l.separators.iter().enumerate() {
            let line = IRect {
                x: sep.x + inset as i32,
                y: sep.y + sep.h / 2,
                w: sep.w - 2 * inset as i32,
                h: px(1, dpi).max(1),
            };
            win.set_quad(
                QUAD_SEP + i,
                solid(Z_MARK, line.shifted(origin), 0.0, pal.separator, None),
            );
        }
        let at = |r: IRect, h: i32, dx: f32| {
            [
                origin[0] + r.x as f32 + inset + dx,
                origin[1] + r.y as f32 + (r.h - h) as f32 / 2.0,
            ]
        };
        put_text(
            win,
            TEXT_HEADER,
            HEADER,
            header,
            at(l.header, measure("0", &header).1, 0.0),
            pal.dim,
        );

        let lead = (px(style::ICON, dpi) + px(style::ICON_GAP, dpi)) as f32;
        let text_room = room.saturating_sub(lead as u32).max(1);
        let rows = &l.devices;
        for i in 0..MAX_DEVICES {
            let (text_slot, quad_slot) = (TEXT_DEVICE + i, QUAD_CHECK + i);
            let (Some(row), Some(device)) = (rows.get(i), self.state.devices.get(i)) else {
                win.clear_quad(quad_slot);
                if i == 0 && self.state.devices.is_empty() {
                    put_text(
                        win,
                        text_slot,
                        NO_DEVICE,
                        label,
                        at(rows[0], measure("0", &label).1, lead),
                        pal.dim,
                    );
                } else {
                    put_text(win, text_slot, "", label, [0.0; 2], pal.dim);
                }
                continue;
            };
            let name_style = label.with_max_width(text_room);
            put_text(
                win,
                text_slot,
                &device.name,
                name_style,
                at(*row, measure("0", &label).1, lead),
                pal.text,
            );
            if device.is_default {
                let side = px(style::ICON, dpi) as f32;
                let rect = RectF {
                    x: origin[0] + row.x as f32 + inset,
                    y: origin[1] + row.y as f32 + (row.h as f32 - side) / 2.0,
                    w: side,
                    h: side,
                };
                win.set_quad(
                    quad_slot,
                    solid(Z_ICON, rect, 0.0, pal.text, Some(IMAGE_CHECK)),
                );
            } else {
                win.clear_quad(quad_slot);
            }
        }

        // The settings row.
        let ink = if plated == Some(Target::Settings) {
            pal.plate_text
        } else {
            pal.text
        };
        put_text(
            win,
            TEXT_SETTINGS,
            SETTINGS_LABEL,
            label.with_max_width(room),
            at(l.settings, measure("0", &label).1, 0.0),
            ink,
        );
    }

    fn event(&mut self, event: Event) -> Reply {
        let mut changed = false;
        match event {
            Event::MouseMove { x, y } => {
                if self.dragging {
                    changed |= self.press_track(x);
                }
                let hit = self.target_at(x, y);
                if hit != self.hover {
                    self.hover = hit;
                    changed = true;
                }
            }
            Event::MouseDown { x, y, primary } => {
                let before = self.pressed;
                // A device row does nothing on a click: it keeps its hover plate, with no pressed colour.
                self.pressed = self
                    .target_at(x, y)
                    .filter(|t| primary && !matches!(t, Target::Device(_)));
                // The plate takes its pressed colour (or goes back to the hover one: another button went down).
                changed |= self.pressed.is_some() || before.is_some();
                if self.pressed == Some(Target::Track) {
                    self.dragging = true;
                    self.focus = Some(Target::Track);
                    self.press_track(x);
                    // The thumb takes the accent while the slider is held, even when the value did not move.
                    changed = true;
                }
            }
            Event::MouseUp { x, y, primary } => {
                if primary && self.dragging {
                    self.dragging = false;
                    changed = true;
                }
                if let Some(pressed) = self.pressed.take() {
                    // The pressed plate goes back to the hover one, whatever the button.
                    changed = true;
                    if primary && self.target_at(x, y) == Some(pressed) {
                        match pressed {
                            Target::Mute => changed |= self.toggle_mute(),
                            Target::Settings => return self.open_settings(),
                            Target::Track | Target::Device(_) => {}
                        }
                    }
                }
            }
            // Nobody will release the button: the press and the slider drag end here.
            Event::CaptureLost => {
                changed |= self.pressed.take().is_some() | std::mem::take(&mut self.dragging);
            }
            Event::Key(vk) => match vk {
                VK_ESCAPE => {
                    return Reply {
                        redraw: false,
                        close: true,
                        timer: TimerRequest::Keep,
                    }
                }
                VK_TAB => {
                    self.focus = Some(next_focus(self.focus));
                    changed = true;
                }
                VK_RETURN | VK_SPACE => match self.focus {
                    Some(Target::Mute) => changed |= self.toggle_mute(),
                    Some(Target::Settings) => return self.open_settings(),
                    _ => {}
                },
                _ => {
                    if let Some(percent) = key_target(vk, self.state.percent()) {
                        changed |= self.set_volume(percent as f32 / 100.0);
                    }
                }
            },
            // The wheel over the popover moves the slider like the wheel over the bar item does: whole notches of
            // `WHEEL_STEP_PERCENT`, a precision wheel adds up.
            Event::Wheel { delta, .. } => {
                let notches = self.wheel.push(delta);
                if notches != 0 {
                    let target = stepped(self.state.percent(), notches);
                    changed |= self.set_volume(target as f32 / 100.0);
                }
            }
            Event::Char('m' | 'M') => changed |= self.toggle_mute(),
            Event::Char(_) | Event::Timer => {}
        }
        Reply {
            redraw: changed,
            close: false,
            timer: TimerRequest::Keep,
        }
    }

    fn external_changed(&mut self) -> Reply {
        // A drag owns the value while it lasts: the echo of our own change would only make the thumb jitter.
        if self.dragging {
            return Reply::IDLE;
        }
        self.reread()
    }

    fn closed(&mut self, _: CloseReason) {}
}

impl Pinnable for Volume {
    fn id(&self) -> &'static str {
        "volume"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }
}

impl Volume {
    fn open_settings(&mut self) -> Reply {
        (self.hooks.open_settings)();
        Reply {
            redraw: false,
            close: true,
            timer: TimerRequest::Keep,
        }
    }
}

#[cfg(test)]
mod tests;
