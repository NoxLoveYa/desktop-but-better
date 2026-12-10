//! The boxes of the display popover (`docs/display-item.md` 11) and the slider maths. Pure.

use super::super::{pin_box, IRect, PIN_GAP};
use super::{
    px, style, GAP, MAX_W, MIN_W, PILL_H, SLIDER_ROW_H, THUMB, TITLE_H, TRACK_H, TRACK_MIN_W,
};

/// What the user can point at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The slider's band of display `i`.
    Slider(usize),
    /// The HDR pill of display `i`.
    Pill(usize),
    /// Mode row `i` (in [`dbb_win::display::topology::MODES`] order).
    Mode(usize),
    Settings,
}

/// The widths (device pixels) the layout needs from the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Widths {
    /// The widest of "100%", "Checking…" and "No answer".
    pub percent: i32,
    /// The widest display name with its "Main" tag.
    pub name: i32,
    /// "HDR", without the pill's own padding.
    pub pill: i32,
    /// The widest mode label and "Display settings…".
    pub rows: i32,
    /// The widest of the dim lines (notes, mode line, unsupported line, intro).
    pub lines: i32,
}

/// What each display needs room for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplaySpec {
    pub pill: bool,
    /// A slider (else the dim "use the monitor's buttons" line).
    pub track: bool,
    /// A note line under the display.
    pub note: bool,
}

/// The shape of the popover.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spec {
    /// The line under the title (remote session, no displays).
    pub intro: bool,
    pub displays: Vec<DisplaySpec>,
    /// Mode rows (0 or 4).
    pub modes: usize,
    pub mode_line: bool,
}

/// The boxes of one display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayBoxes {
    /// The name row; the name and its "Main" tag sit at its left, up to the pill.
    pub name: IRect,
    pub pill: Option<IRect>,
    /// The slider row, or the dim line in its place.
    pub row: IRect,
    /// The slider's hit area (the row between the sun and the percent); `None` for the dim line.
    pub band: Option<IRect>,
    pub sun: IRect,
    pub track: IRect,
    pub percent: IRect,
    pub note: Option<IRect>,
}

/// Where everything is, in glass pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub title: IRect,
    /// The pin button, at the right end of the title row.
    pub pin: IRect,
    pub intro: Option<IRect>,
    pub displays: Vec<DisplayBoxes>,
    /// Between the displays, before the mode block and before the settings row.
    pub separators: Vec<IRect>,
    pub mode_header: Option<IRect>,
    pub modes: Vec<IRect>,
    pub mode_line: Option<IRect>,
    pub settings: IRect,
}

fn pill_w(dpi: u32, widths: Widths) -> i32 {
    widths.pill + 2 * px(style::ROW_PAD_X, dpi)
}

/// The popover's width: the least that holds every row, between the minimum and the maximum.
fn width(dpi: u32, widths: Widths) -> i32 {
    let (pad, inset, gap) = (
        px(style::PAD, dpi),
        px(style::ROW_PAD_X, dpi),
        px(GAP, dpi),
    );
    let edge = 2 * (pad + inset);
    let slider_min = edge
        + px(style::ICON, dpi)
        + gap
        + px(TRACK_MIN_W, dpi)
        + gap
        + widths.percent;
    let name_min = edge + widths.name + gap + pill_w(dpi, widths);
    let rows_min = edge
        + (px(style::ICON, dpi) + px(style::ICON_GAP, dpi) + widths.rows).max(widths.lines);
    px(MIN_W, dpi)
        .max(slider_min)
        .max(name_min)
        .max(rows_min)
        .min(px(MAX_W, dpi).max(slider_min))
}

impl Layout {
    pub fn new(dpi: u32, widths: Widths, spec: &Spec) -> Self {
        let pad = px(style::PAD, dpi);
        let w = width(dpi, widths);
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
        let title = next(px(TITLE_H, dpi));
        let pin = pin_box(title, dpi);
        let intro = spec.intro.then(|| next(px(style::ROW_H, dpi)));
        let sep_h = px(style::SEPARATOR_H, dpi);
        let mut separators = Vec::new();
        let mut displays = Vec::with_capacity(spec.displays.len());
        for (i, d) in spec.displays.iter().enumerate() {
            if i > 0 {
                separators.push(next(sep_h));
            }
            let name = next(px(style::ROW_H, dpi));
            let row = next(if d.track {
                px(SLIDER_ROW_H, dpi)
            } else {
                px(style::ROW_H, dpi)
            });
            let note = d.note.then(|| next(px(style::ROW_H, dpi)));
            displays.push(display_boxes(dpi, widths, *d, name, row, note));
        }
        let (mut mode_header, mut modes, mut mode_line) = (None, Vec::new(), None);
        if spec.modes > 0 {
            if spec.intro || !spec.displays.is_empty() {
                separators.push(next(sep_h));
            }
            mode_header = Some(next(px(style::HEADER_H, dpi)));
            modes = (0..spec.modes).map(|_| next(px(style::ROW_H, dpi))).collect();
            mode_line = spec.mode_line.then(|| next(px(style::ROW_H, dpi)));
        }
        separators.push(next(sep_h));
        let settings = next(px(style::ROW_H, dpi));
        Self {
            w,
            h: y + pad,
            title,
            pin,
            intro,
            displays,
            separators,
            mode_header,
            modes,
            mode_line,
            settings,
        }
    }

    /// The control at a point of the glass (the caller drops the ones that take no input: a dimmed mode row).
    pub fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        for (i, d) in self.displays.iter().enumerate() {
            if d.pill.is_some_and(|p| p.contains(x, y)) {
                return Some(Target::Pill(i));
            }
            if d.band.is_some_and(|b| b.contains(x, y)) {
                return Some(Target::Slider(i));
            }
        }
        if self.settings.contains(x, y) {
            return Some(Target::Settings);
        }
        self.modes
            .iter()
            .position(|r| r.contains(x, y))
            .map(Target::Mode)
    }

    pub fn rect(&self, t: Target) -> IRect {
        match t {
            Target::Slider(i) => self.displays[i].band.unwrap_or_default(),
            Target::Pill(i) => self.displays[i].pill.unwrap_or_default(),
            Target::Mode(i) => self.modes.get(i).copied().unwrap_or_default(),
            Target::Settings => self.settings,
        }
    }
}

fn display_boxes(
    dpi: u32,
    widths: Widths,
    spec: DisplaySpec,
    name: IRect,
    row: IRect,
    note: Option<IRect>,
) -> DisplayBoxes {
    let (inset, gap) = (px(style::ROW_PAD_X, dpi), px(GAP, dpi));
    let pill = spec.pill.then(|| {
        let (pw, ph) = (pill_w(dpi, widths), px(PILL_H, dpi));
        IRect {
            x: name.x + name.w - inset - pw,
            y: name.y + (name.h - ph) / 2,
            w: pw,
            h: ph,
        }
    });
    let icon = px(style::ICON, dpi);
    let sun = IRect {
        x: row.x + inset,
        y: row.y + (row.h - icon) / 2,
        w: icon,
        h: icon,
    };
    let percent = IRect {
        x: row.x + row.w - inset - widths.percent,
        y: row.y,
        w: widths.percent,
        h: row.h,
    };
    let band_x = sun.x + sun.w + gap;
    let band = IRect {
        x: band_x,
        y: row.y,
        w: (percent.x - gap - band_x).max(1),
        h: row.h,
    };
    let (thumb, track_h) = (px(THUMB, dpi), px(TRACK_H, dpi).max(1));
    let track = IRect {
        x: band.x + thumb / 2,
        y: row.y + (row.h - track_h) / 2,
        w: (band.w - thumb).max(1),
        h: track_h,
    };
    DisplayBoxes {
        name,
        pill,
        row,
        band: spec.track.then_some(band),
        sun,
        track,
        percent,
        note,
    }
}

/// The percent (0 to 100) for a pointer at glass x `x` on a track from `left` for `width` pixels: the ends and
/// everything beyond them are 0 and 100 %.
pub fn percent_at(x: i32, left: i32, width: i32) -> u8 {
    if width <= 0 {
        return 0;
    }
    let fraction = (f64::from(x - left) / f64::from(width)).clamp(0.0, 1.0);
    (fraction * 100.0).round() as u8
}

/// Where the thumb's centre is (glass x) for `percent` on a track from `left` for `width` pixels.
pub fn thumb_x(percent: u8, left: i32, width: i32) -> f32 {
    left as f32 + width as f32 * f32::from(percent.min(100)) / 100.0
}

/// The thumb's diameter in device pixels: `base`, and a quarter more while the pointer is on the slider or holds it.
pub fn thumb_size(base: i32, raised: bool) -> i32 {
    if raised {
        base + base / 4
    } else {
        base
    }
}

/// The width the title text may take: up to the pin button.
pub fn title_room(layout: &Layout, dpi: u32) -> i32 {
    (layout.pin.x - px(PIN_GAP, dpi) - layout.title.x).max(1)
}
