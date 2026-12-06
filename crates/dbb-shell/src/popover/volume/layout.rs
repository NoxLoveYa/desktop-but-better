//! The boxes of the volume popover, the slider maths and the keyboard focus ring.

use super::super::{pin_box, pin_room, IRect};
use super::{
    px, style, GAP, KEY_STEP, MAX_W, MIN_W, MUTE_BTN, MUTE_INSET, PAGE_STEP, SLIDER_ROW_H, THUMB,
    TRACK_H, TRACK_MIN_W, VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_UP,
};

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

/// The popover's width: the least that holds the slider row and the device rows, between the minimum and the maximum.
fn width(dpi: u32, widths: Widths) -> i32 {
    let (pad, inset) = (px(style::PAD, dpi), px(style::ROW_PAD_X, dpi));
    let (btn, gap) = (px(MUTE_BTN, dpi), px(GAP, dpi));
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
    px(MIN_W, dpi)
        .max(slider_min)
        .max(rows_min)
        .min(px(MAX_W, dpi).max(slider_min))
}

impl Layout {
    /// `rows`: how many device rows (at least one is made).
    pub fn new(dpi: u32, widths: Widths, rows: usize) -> Self {
        let pad = px(style::PAD, dpi);
        let (btn, gap, thumb) = (px(MUTE_BTN, dpi), px(GAP, dpi), px(THUMB, dpi));
        let w = width(dpi, widths);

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
            x: pin.x - px(super::super::PIN_GAP, dpi) - widths.percent,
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
pub(super) fn next_focus(f: Option<Target>) -> Target {
    match f {
        None => Target::Track,
        Some(Target::Track) => Target::Mute,
        Some(Target::Mute) => Target::Settings,
        // A device row is not on the focus ring: Tab from it starts again.
        Some(Target::Settings | Target::Device(_)) => Target::Track,
    }
}
