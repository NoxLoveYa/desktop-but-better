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
mod tests {
    use super::*;
    use dbb_win::audio::Device;
    use std::cell::RefCell;

    thread_local! {
        static SYSTEM: RefCell<State> = RefCell::new(State::default());
        static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn device(name: &str, is_default: bool) -> Device {
        Device {
            id: format!("id-{name}"),
            name: name.to_string(),
            is_default,
        }
    }

    fn system(volume: f32, muted: bool, devices: &[(&str, bool)]) {
        SYSTEM.with(|s| {
            *s.borrow_mut() = State {
                available: true,
                volume,
                muted,
                devices: devices.iter().map(|(n, d)| device(n, *d)).collect(),
            }
        });
        LOG.with(|l| l.borrow_mut().clear());
    }

    fn calls() -> Vec<String> {
        LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
    }

    fn read() -> State {
        SYSTEM.with(|s| s.borrow().clone())
    }

    fn set_volume(v: f32) {
        LOG.with(|l| l.borrow_mut().push(format!("volume {:.2}", v)));
    }

    fn set_muted(m: bool) {
        LOG.with(|l| l.borrow_mut().push(format!("muted {m}")));
    }

    fn open_settings() {
        LOG.with(|l| l.borrow_mut().push("settings".into()));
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

    fn popover(volume: f32, muted: bool) -> Volume {
        system(volume, muted, &[("Speakers", true), ("Headphones", false)]);
        let anchor = Anchor::Below(Rect {
            left: 1700,
            top: 5,
            right: 1730,
            bottom: 32,
        });
        Volume::with(
            anchor,
            work(),
            96,
            Hooks {
                read,
                set_volume,
                set_muted,
                open_settings,
            },
            fixed_measure,
        )
    }

    /// Glass pixels of a box's middle, as screen pixels.
    fn screen(v: &Volume, r: IRect) -> (i32, i32) {
        let [x, y] = r.centre();
        (v.glass.left + x as i32, v.glass.top + y as i32)
    }

    fn at_track(v: &Volume, percent: i32) -> (i32, i32) {
        let t = v.layout.track;
        (v.glass.left + t.x + t.w * percent / 100, v.glass.top + t.y)
    }

    fn click(v: &mut Volume, r: IRect) -> Reply {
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
    fn the_layout_stacks_the_sections_inside_the_padding() {
        let l = Layout::new(
            96,
            Widths {
                percent: 30,
                device: 100,
                action: 90,
            },
            2,
        );
        assert_eq!(l.w, MIN_W);
        assert_eq!(l.band.y, 6);
        // Under the slider row: separator, header, two devices, separator, settings.
        let rows = [
            l.separators[0],
            l.header,
            l.devices[0],
            l.devices[1],
            l.separators[1],
            l.settings,
        ];
        assert_eq!(rows[0].y, 6 + SLIDER_ROW_H);
        for pair in rows.windows(2) {
            assert_eq!(pair[0].y + pair[0].h, pair[1].y, "no gap, no overlap");
        }
        assert!(rows.iter().all(|r| r.x == 6 && r.w == l.w - 12));
        assert_eq!(l.h, l.settings.y + l.settings.h + 6);
        assert_eq!(l.devices[0].h, style::ROW_H);
    }

    #[test]
    fn the_slider_row_runs_mute_then_track_then_percent_without_overlap() {
        let l = Layout::new(
            96,
            Widths {
                percent: 30,
                device: 100,
                action: 90,
            },
            1,
        );
        assert!(l.mute.x + l.mute.w < l.band.x);
        assert!(l.band.x + l.band.w < l.percent.x);
        assert_eq!(
            l.percent.x + l.percent.w + super::super::PIN_GAP,
            l.pin.x,
            "the level, then the pin button"
        );
        // The thumb overhangs the track by half its width on each side, inside the band.
        assert_eq!(l.track.x, l.band.x + THUMB / 2);
        assert_eq!(l.track.x + l.track.w, l.band.x + l.band.w - THUMB / 2);
        assert!(l.track.w >= TRACK_MIN_W - THUMB);
        assert_eq!(
            l.mute.y + l.mute.h / 2,
            l.band.y + l.band.h / 2,
            "centred on the row"
        );
    }

    #[test]
    fn the_pin_button_ends_the_slider_row_and_is_apart_from_every_control() {
        for (dpi, widths, rows) in [
            (
                96,
                Widths {
                    percent: 30,
                    device: 100,
                    action: 90,
                },
                2,
            ),
            (
                96,
                Widths {
                    percent: 30,
                    device: 5000,
                    action: 90,
                },
                1,
            ),
            (
                96,
                Widths {
                    percent: 60,
                    device: 10,
                    action: 10,
                },
                0,
            ),
            (
                144,
                Widths {
                    percent: 45,
                    device: 100,
                    action: 90,
                },
                3,
            ),
        ] {
            let l = Layout::new(dpi, widths, rows);
            let pin = l.pin;
            assert_eq!(
                (pin.x + pin.w, pin.w),
                (l.w - px(style::PAD, dpi), px(super::super::PIN_BTN, dpi)),
                "flush right in the slider row"
            );
            assert!(
                pin.y >= l.band.y && pin.y + pin.h <= l.band.y + l.band.h,
                "{pin:?} in the slider row {:?}",
                l.band
            );
            assert!(
                l.percent.x + l.percent.w < pin.x && l.band.x + l.band.w < l.percent.x,
                "mute, track, level, pin in a row"
            );
            // No control answers on the button: its hit test is the wrapper's alone.
            let [x, y] = pin.centre();
            assert_eq!(l.target_at(x as i32, y as i32), None);
            assert!(l.track.w > 0);
        }
    }

    #[test]
    fn a_click_on_the_pin_pins_and_the_wheel_and_the_slider_still_work_while_pinned() {
        let v = popover(0.5, false);
        let (pin_at, mute_at) = (screen(&v, v.layout.pin), screen(&v, v.layout.mute));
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
        assert!(calls().is_empty(), "the pin is no mute button");
        // Pinned: the wheel over the popover moves the level by notches.
        let r = p.event(Event::Wheel {
            x: pin_at.0,
            y: pin_at.1,
            delta: 120,
        });
        assert!(r.redraw && !r.close);
        assert_eq!(calls(), ["volume 0.52"]);
        // The mute button still toggles: the click is the popover's.
        p.event(Event::MouseDown {
            x: mute_at.0,
            y: mute_at.1,
            primary: true,
        });
        assert!(
            p.event(Event::MouseUp {
                x: mute_at.0,
                y: mute_at.1,
                primary: true
            })
            .redraw
        );
        assert_eq!(calls(), ["muted true"]);
        assert_eq!(p.take_pin_request(), None);
    }

    #[test]
    fn a_long_device_name_widens_the_popover_up_to_the_maximum() {
        let wide = Layout::new(
            96,
            Widths {
                percent: 30,
                device: 300,
                action: 90,
            },
            1,
        );
        assert_eq!(
            wide.w,
            2 * (6 + style::ROW_PAD_X) + style::ICON + style::ICON_GAP + 300
        );
        let huge = Layout::new(
            96,
            Widths {
                percent: 30,
                device: 5000,
                action: 90,
            },
            1,
        );
        assert_eq!(huge.w, MAX_W);
        assert_eq!(
            Layout::new(
                192,
                Widths {
                    percent: 60,
                    device: 10_000,
                    action: 180
                },
                1
            )
            .w,
            2 * MAX_W
        );
        assert!(huge.track.w > 0);
    }

    #[test]
    fn the_scale_grows_every_size() {
        let one = Layout::new(
            96,
            Widths {
                percent: 30,
                device: 100,
                action: 90,
            },
            2,
        );
        let two = Layout::new(
            192,
            Widths {
                percent: 60,
                device: 200,
                action: 180,
            },
            2,
        );
        assert_eq!((two.w, two.h), (2 * one.w, 2 * one.h));
    }

    #[test]
    fn without_a_device_one_row_says_so() {
        let l = Layout::new(96, Widths::default(), 0);
        assert_eq!(l.devices.len(), 1);
    }

    #[test]
    fn a_point_finds_its_control() {
        let l = Layout::new(
            96,
            Widths {
                percent: 30,
                device: 100,
                action: 90,
            },
            2,
        );
        let c = |r: IRect| (r.centre()[0] as i32, r.centre()[1] as i32);
        let (x, y) = c(l.mute);
        assert_eq!(l.target_at(x, y), Some(Target::Mute));
        let (x, y) = c(l.band);
        assert_eq!(l.target_at(x, y), Some(Target::Track));
        let (x, y) = c(l.settings);
        assert_eq!(l.target_at(x, y), Some(Target::Settings));
        // A device row is a target that lights up (the default cannot be switched from here: it has no action).
        let (x, y) = c(l.devices[1]);
        assert_eq!(l.target_at(x, y), Some(Target::Device(1)));
        assert_eq!(l.rect(Target::Device(1)), l.devices[1]);
        assert_eq!(l.target_at(0, 0), None);
        // The header and the separators are not.
        let (x, y) = c(l.header);
        assert_eq!(l.target_at(x, y), None);
        let (x, y) = c(l.separators[0]);
        assert_eq!(l.target_at(x, y), None);
    }

    #[test]
    fn the_slider_maps_pixels_to_whole_percent_and_clamps() {
        // A track from 100, 200 px wide.
        assert_eq!(volume_at(100, 100, 200), 0.0);
        assert_eq!(volume_at(200, 100, 200), 0.5);
        assert_eq!(volume_at(300, 100, 200), 1.0);
        assert_eq!(volume_at(-50, 100, 200), 0.0);
        assert_eq!(volume_at(9999, 100, 200), 1.0);
        assert_eq!(
            volume_at(101, 100, 200),
            0.01,
            "half a percent rounds to the nearest"
        );
        assert_eq!(volume_at(150, 100, 0), 0.0, "a track without width");
        assert_eq!(thumb_x(0, 100, 200), 100.0);
        assert_eq!(thumb_x(50, 100, 200), 200.0);
        assert_eq!(thumb_x(100, 100, 200), 300.0);
        assert_eq!(thumb_x(250, 100, 200), 300.0, "never past the end");
    }

    #[test]
    fn the_keys_move_the_slider() {
        assert_eq!(
            (key_target(VK_RIGHT, 50), key_target(VK_UP, 50)),
            (Some(52), Some(52))
        );
        assert_eq!(
            (key_target(VK_LEFT, 50), key_target(VK_DOWN, 50)),
            (Some(48), Some(48))
        );
        assert_eq!(
            (key_target(VK_PRIOR, 50), key_target(VK_NEXT, 50)),
            (Some(60), Some(40))
        );
        assert_eq!(
            (key_target(VK_HOME, 50), key_target(VK_END, 50)),
            (Some(0), Some(100))
        );
        assert_eq!(
            (
                key_target(VK_UP, 99),
                key_target(VK_DOWN, 1),
                key_target(VK_NEXT, 4),
                key_target(VK_PRIOR, 95)
            ),
            (Some(100), Some(0), Some(0), Some(100))
        );
        assert_eq!(key_target(0x41, 50), None);
    }

    #[test]
    fn it_opens_under_its_anchor_and_shows_the_state() {
        let mut v = popover(0.4, false);
        assert_eq!(v.state.percent(), 40);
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
    }

    #[test]
    fn a_press_on_the_track_sets_the_volume_and_a_drag_follows() {
        let mut v = popover(0.4, false);
        let (x, y) = at_track(&v, 75);
        let r = v.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        assert!(r.redraw && !r.close);
        assert_eq!(calls(), ["volume 0.75"]);
        // The drag goes on outside the glass, left of the track: 0 %.
        let r = v.event(Event::MouseMove {
            x: v.glass.left - 300,
            y: v.glass.bottom + 50,
        });
        assert!(r.redraw);
        assert_eq!(calls(), ["volume 0.00"]);
        // Same place: the same percent is not sent again.
        v.event(Event::MouseMove {
            x: v.glass.left - 301,
            y: v.glass.bottom + 50,
        });
        assert!(calls().is_empty());
        v.event(Event::MouseUp {
            x,
            y,
            primary: true,
        });
        assert!(!v.dragging);
        // A move after the release does not set anything.
        v.event(Event::MouseMove { x, y });
        assert!(calls().is_empty());
        assert_eq!(v.state.percent(), 0);
    }

    #[test]
    fn a_secondary_button_does_nothing_on_the_slider() {
        let mut v = popover(0.4, false);
        let (x, y) = at_track(&v, 75);
        v.event(Event::MouseDown {
            x,
            y,
            primary: false,
        });
        v.event(Event::MouseUp {
            x,
            y,
            primary: false,
        });
        assert!(calls().is_empty() && !v.dragging);
    }

    #[test]
    fn raising_the_volume_of_a_muted_device_unmutes_it_in_the_popover_too() {
        let mut v = popover(0.4, true);
        let (x, y) = at_track(&v, 40);
        assert!(
            v.event(Event::MouseDown {
                x,
                y,
                primary: true
            })
            .redraw
        );
        assert_eq!(
            calls(),
            ["volume 0.40"],
            "the same percent still goes out: it carries the unmute"
        );
        assert!(!v.state.muted);
    }

    #[test]
    fn the_mute_button_toggles_on_a_click_and_not_on_a_press_alone() {
        let mut v = popover(0.4, false);
        let mute = v.layout.mute;
        let (x, y) = screen(&v, mute);
        v.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        assert!(calls().is_empty(), "the click is the release");
        assert!(
            v.event(Event::MouseUp {
                x,
                y,
                primary: true
            })
            .redraw
        );
        assert_eq!(calls(), ["muted true"]);
        assert!(v.state.muted);
        click(&mut v, mute);
        assert_eq!(calls(), ["muted false"]);
        // Pressed on the button, released elsewhere: no click.
        v.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        v.event(Event::MouseUp {
            x: v.glass.left,
            y: v.glass.top,
            primary: true,
        });
        assert!(calls().is_empty());
    }

    #[test]
    fn the_settings_row_opens_the_sound_page_and_closes() {
        let mut v = popover(0.4, false);
        let row = v.layout.settings;
        let r = click(&mut v, row);
        assert!(r.close);
        assert_eq!(calls(), ["settings"]);
        assert_eq!(SOUND_SETTINGS, "ms-settings:sound");
    }

    #[test]
    fn a_press_on_a_device_row_keeps_the_hover_plate_and_does_nothing() {
        let mut v = popover(0.4, false);
        let row = v.layout.devices[1];
        let (x, y) = screen(&v, row);
        assert!(v.event(Event::MouseMove { x, y }).redraw);
        assert_eq!(v.hover, Some(Target::Device(1)));
        assert!(
            !v.event(Event::MouseDown {
                x,
                y,
                primary: true
            })
            .redraw,
            "no pressed colour on a row that does nothing"
        );
        assert_eq!(v.pressed, None);
        let r = v.event(Event::MouseUp {
            x,
            y,
            primary: true,
        });
        assert!(!r.redraw && !r.close);
        assert!(calls().is_empty());
        assert_eq!((v.state.percent(), v.state.muted), (40, false));
    }

    #[test]
    fn a_press_never_stays_drawn_after_any_button_up_and_a_lost_capture_ends_a_drag() {
        let mut v = popover(0.4, false);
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
        assert!(r.redraw && !r.close);
        assert_eq!(
            v.pressed, None,
            "the other button's release clears the plate"
        );
        // A drag on the slider: the capture goes, the button-up never comes.
        let (tx, ty) = at_track(&v, 75);
        v.event(Event::MouseDown {
            x: tx,
            y: ty,
            primary: true,
        });
        assert!(v.dragging);
        calls();
        assert!(v.event(Event::CaptureLost).redraw);
        assert!(!v.dragging && v.pressed.is_none());
        v.event(Event::MouseMove {
            x: v.glass.left - 300,
            y: v.glass.bottom + 50,
        });
        assert!(
            calls().is_empty(),
            "the thumb no longer follows the pointer"
        );
        assert!(!v.event(Event::CaptureLost).redraw);
    }

    #[test]
    fn the_placeholder_row_without_a_device_does_not_light_up() {
        system(0.4, false, &[("Speakers", true)]);
        let anchor = Anchor::Below(Rect {
            left: 1700,
            top: 5,
            right: 1730,
            bottom: 32,
        });
        let mut v = Volume::with(
            anchor,
            work(),
            96,
            Hooks {
                read,
                set_volume,
                set_muted,
                open_settings,
            },
            fixed_measure,
        );
        // One device, one row: a second row does not exist. With no device at all the one row is the placeholder.
        v.state.devices.clear();
        let (x, y) = screen(&v, v.layout.devices[0]);
        assert_eq!(v.target_at(x, y), None);
        assert!(!v.event(Event::MouseMove { x, y }).redraw);
    }

    #[test]
    fn the_thumb_grows_a_quarter_under_the_pointer() {
        assert_eq!(thumb_size(16, false), 16);
        assert_eq!(thumb_size(16, true), 20);
        assert_eq!(thumb_size(24, true), 30);
        assert!(thumb_size(1, true) >= 1);
    }

    #[test]
    fn a_pressed_button_asks_for_the_pressed_plate_and_a_release_elsewhere_clears_it() {
        let mut v = popover(0.4, false);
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
        assert_eq!(v.pressed, Some(Target::Settings));
        let r = v.event(Event::MouseUp {
            x: v.glass.left + 1,
            y: v.glass.top + 1,
            primary: true,
        });
        assert!(r.redraw && !r.close);
        assert_eq!(v.pressed, None);
        assert!(calls().is_empty());
    }

    #[test]
    fn it_is_centred_under_a_centred_anchor() {
        system(0.4, false, &[("Speakers", true)]);
        let item = Rect {
            left: 900,
            top: 5,
            right: 932,
            bottom: 32,
        };
        let v = Volume::with(
            Anchor::BelowCentred(item),
            work(),
            96,
            Hooks {
                read,
                set_volume,
                set_muted,
                open_settings,
            },
            fixed_measure,
        );
        assert_eq!(v.glass.left + v.glass.right, item.left + item.right);
    }

    #[test]
    fn the_keys_set_the_volume_and_escape_closes() {
        let mut v = popover(0.4, false);
        assert!(v.event(Event::Key(VK_RIGHT)).redraw);
        assert_eq!(calls(), ["volume 0.42"]);
        v.event(Event::Key(VK_PRIOR));
        assert_eq!(calls(), ["volume 0.52"]);
        v.event(Event::Key(VK_END));
        assert_eq!(calls(), ["volume 1.00"]);
        assert!(!v.event(Event::Key(VK_END)).redraw, "already at 100");
        assert!(calls().is_empty());
        v.event(Event::Key(VK_HOME));
        assert_eq!(calls(), ["volume 0.00"]);
        assert!(v.event(Event::Key(VK_ESCAPE)).close);
        let r = v.event(Event::Key(0x41));
        assert!(!r.close && !r.redraw);
    }

    #[test]
    fn the_wheel_over_the_popover_moves_the_slider_by_notches() {
        let mut v = popover(0.4, false);
        let (x, y) = screen(&v, v.layout.settings);
        assert!(v.event(Event::Wheel { x, y, delta: 120 }).redraw);
        assert_eq!(calls(), ["volume 0.42"]);
        v.event(Event::Wheel { x, y, delta: -240 });
        assert_eq!(calls(), ["volume 0.38"]);
        // A precision wheel: nothing until the deltas add up to a notch.
        assert!(!v.event(Event::Wheel { x, y, delta: 60 }).redraw);
        assert!(calls().is_empty());
        assert!(v.event(Event::Wheel { x, y, delta: 60 }).redraw);
        assert_eq!(calls(), ["volume 0.40"]);
        // At the end nothing more is sent.
        v.event(Event::Key(VK_END));
        calls();
        assert!(!v.event(Event::Wheel { x, y, delta: 120 }).redraw);
        assert!(calls().is_empty());
    }

    #[test]
    fn m_mutes_and_tab_walks_the_controls_before_enter_presses_one() {
        let mut v = popover(0.4, false);
        v.event(Event::Char('m'));
        assert_eq!(calls(), ["muted true"]);
        v.event(Event::Char('M'));
        assert_eq!(calls(), ["muted false"]);
        // Nothing has the focus: Enter does nothing.
        assert!(!v.event(Event::Key(VK_RETURN)).close);
        v.event(Event::Key(VK_TAB));
        assert_eq!(v.focus, Some(Target::Track));
        v.event(Event::Key(VK_TAB));
        assert_eq!(v.focus, Some(Target::Mute));
        v.event(Event::Key(VK_SPACE));
        assert_eq!(calls(), ["muted true"]);
        v.event(Event::Key(VK_TAB));
        assert_eq!(v.focus, Some(Target::Settings));
        assert!(v.event(Event::Key(VK_RETURN)).close);
        assert_eq!(calls(), ["settings"]);
        v.event(Event::Key(VK_TAB));
        assert_eq!(v.focus, Some(Target::Track), "round");
    }

    #[test]
    fn hover_marks_a_control_and_leaving_clears_it() {
        let mut v = popover(0.4, false);
        let (x, y) = screen(&v, v.layout.mute);
        assert!(v.event(Event::MouseMove { x, y }).redraw);
        assert_eq!(v.hover, Some(Target::Mute));
        assert!(
            !v.event(Event::MouseMove { x, y }).redraw,
            "the same control again"
        );
        assert!(
            v.event(Event::MouseMove {
                x: v.glass.left + 1,
                y: v.glass.top + 1
            })
            .redraw
        );
        assert_eq!(v.hover, None);
    }

    #[test]
    fn a_change_outside_is_read_and_drawn() {
        let mut v = popover(0.4, false);
        assert_eq!(v.external_changed(), Reply::IDLE, "nothing changed");
        system(0.8, true, &[("Speakers", true), ("Headphones", false)]);
        let size = (v.layout.w, v.layout.h);
        let r = v.external_changed();
        assert!(r.redraw && !r.close);
        assert_eq!((v.state.percent(), v.state.muted), (80, true));
        assert_eq!(
            (v.layout.w, v.layout.h),
            size,
            "the same devices: the same size"
        );
    }

    #[test]
    fn a_drag_ignores_the_echo_of_its_own_changes() {
        let mut v = popover(0.4, false);
        let (x, y) = at_track(&v, 75);
        v.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        system(0.2, false, &[("Speakers", true)]);
        assert_eq!(v.external_changed(), Reply::IDLE);
        assert_eq!(v.state.percent(), 75);
    }

    #[test]
    fn a_device_that_comes_or_goes_changes_the_size() {
        let mut v = popover(0.4, false);
        let before = v.layout.h;
        system(
            0.4,
            false,
            &[
                ("Speakers", true),
                ("Headphones", false),
                ("A much longer USB headset name", false),
            ],
        );
        let r = v.external_changed();
        assert!(r.redraw);
        assert_eq!(v.layout.devices.len(), 3);
        assert_eq!(v.layout.h, before + style::ROW_H);
        assert_eq!(
            (v.glass.width(), v.glass.height()),
            (v.layout.w, v.layout.h),
            "placed again at the new size"
        );
        assert_eq!(v.glass.top, 32 + style::ANCHOR_GAP);
    }

    #[test]
    fn the_last_output_device_going_away_closes_the_popover() {
        let mut v = popover(0.4, false);
        SYSTEM.with(|s| *s.borrow_mut() = State::default());
        assert!(v.external_changed().close);
    }

    #[test]
    fn only_the_first_devices_are_shown() {
        let names: Vec<String> = (0..12).map(|i| format!("Device {i}")).collect();
        let devices: Vec<(&str, bool)> = names.iter().map(|n| (n.as_str(), false)).collect();
        system(0.4, false, &devices);
        let anchor = Anchor::Below(Rect {
            left: 1700,
            top: 5,
            right: 1730,
            bottom: 32,
        });
        let v = Volume::with(
            anchor,
            work(),
            96,
            Hooks {
                read,
                set_volume,
                set_muted,
                open_settings,
            },
            fixed_measure,
        );
        assert_eq!(v.state.devices.len(), MAX_DEVICES);
        assert_eq!(v.layout.devices.len(), MAX_DEVICES);
    }
}
