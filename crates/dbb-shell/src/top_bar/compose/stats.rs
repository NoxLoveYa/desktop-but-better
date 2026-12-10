//! The stats item of the right group (`docs/status-items-extra.md` 6.4): one segment per value, each a glyph and a value in a
//! cell as wide as the widest text the value can take, so a tick never changes the item's width and never moves the items
//! around it. A graph segment has a row of small bars in the cell instead of the text.
//!
//! The GPU temperature belongs to the GPU: after the GPU's segment it is a thin divider, a small thermometer and the value in
//! dimmer ink; without the GPU's load it follows a GPU glyph of its own, with no divider.

use dbb_win::{glyph::Glyph, text::TextStyle};

use super::fit::Cursor;
use super::{place, Area, Geo, Item, Label, Measure, TEXT_PAD};
use crate::bar::Rect;

/// The bars of a graph segment (the last samples, oldest first).
pub const SPARK_BARS: usize = 10;
/// The most glyphs the item shows: CPU, memory, GPU and the thermometer (or, without the GPU's load, a GPU glyph in front
/// of the thermometer).
pub const MAX_STAT_GLYPHS: usize = 4;
/// The opacity of the GPU temperature (its thermometer and its value), and of the divider before it. In high contrast the
/// painter draws all three solid (`bars::paint_status`).
pub const TEMP_OPACITY: f32 = 0.62;
pub const DIVIDER_OPACITY: f32 = 0.28;
/// A bar's width and the space between two bars, at 100 %.
const SPARK_BAR_PX: i32 = 2;
const SPARK_GAP_PX: i32 = 1;
/// The height of a graph's box, at 100 %.
const SPARK_H: i32 = 14;
/// Between two segments, at 100 %.
const SEGMENT_GAP: i32 = 8;
/// A component glyph's box, and the thermometer's (three quarters of it), at 100 %.
const GLYPH_PX: i32 = 16;
const TEMP_GLYPH_PX: i32 = 12;
/// Between a component glyph and its value, and between the thermometer and its value.
const GLYPH_GAP: i32 = 2;
const TEMP_GAP: i32 = 1;
/// Between the GPU's value and the divider, and between the divider and the thermometer.
const DIVIDER_BEFORE: i32 = 5;
const DIVIDER_AFTER: i32 = 1;
/// The divider's width at 100 %, and its height as a share of the text's, in percent.
const DIVIDER_PX: i32 = 1;
const DIVIDER_SHARE: i32 = 55;

/// What a segment shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatKind {
    Cpu,
    Ram,
    Gpu,
    /// The GPU temperature: no glyph of its own, a thermometer that sets it apart from the GPU's load.
    GpuTemp,
    /// The network rate: text with its own arrows, no glyph.
    Net,
}

impl StatKind {
    /// The glyph of a component with a value of its own (the temperature has the thermometer and the network its arrows, see
    /// [`lead`]).
    fn glyph(self) -> Option<Glyph> {
        match self {
            Self::Cpu => Some(Glyph::StatCpu),
            Self::Ram => Some(Glyph::StatMemory),
            Self::Gpu => Some(Glyph::StatGpu),
            Self::GpuTemp | Self::Net => None,
        }
    }
}

/// One value of the item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatSegment {
    pub kind: StatKind,
    /// The text now (`12%`, `62°`, `↓1.2M ↑80K`, or `–` while it is not read yet). Right-aligned in the cell.
    pub value: String,
    /// The widest text this value can take (`100%`, `100°`, `↓999M ↑999M`): the cell's width. Never `value`.
    pub widest: String,
    /// Graph style: the bars, each 0 to 100, instead of the text.
    pub graph: Option<[u8; SPARK_BARS]>,
}

/// What the item shows, left to right (none: no item).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatsInputs {
    pub segments: Vec<StatSegment>,
}

/// The box of one graph segment's bars and what they show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SparkBox {
    pub rect: Rect,
    pub bars: [u8; SPARK_BARS],
    /// A bar's width and the space between two, in window pixels: bar `i` starts at `rect.left + i * (bar_w + gap)`.
    pub bar_w: i32,
    pub gap: i32,
}

/// A glyph of the item: its box (a square), the drawing and how much of the ink it takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatGlyph {
    pub rect: Rect,
    pub glyph: Glyph,
    pub opacity: f32,
}

/// Where the item's texts, glyphs and graphs are, window pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct StatsPlaced {
    /// The values, in order (the temperature dimmer). A text that cannot be measured is left out.
    pub texts: Vec<Label>,
    pub sparks: Vec<SparkBox>,
    /// The glyphs, left to right.
    pub glyphs: Vec<StatGlyph>,
    /// The thin line before the thermometer, drawn at [`DIVIDER_OPACITY`] of the ink.
    pub divider: Option<Rect>,
}

/// A piece of what stands left of a segment's cell.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Piece {
    /// Empty room, window pixels.
    Gap(i32),
    Divider,
    Glyph {
        glyph: Glyph,
        px: i32,
        opacity: f32,
    },
}

/// What stands left of the cell of `kind`: the gap from the segment before (none for the first; `joined`: the segment before
/// is the GPU's), the glyphs and their gaps.
fn lead(g: &Geo, kind: StatKind, first: bool, joined: bool) -> Vec<Piece> {
    let glyph = |glyph, px, opacity| Piece::Glyph {
        glyph,
        px: g.s(px),
        opacity,
    };
    let joined = joined && kind == StatKind::GpuTemp;
    let mut pieces = Vec::new();
    if !first {
        let gap = if joined { DIVIDER_BEFORE } else { SEGMENT_GAP };
        pieces.push(Piece::Gap(g.s(gap)));
    }
    if joined {
        pieces.push(Piece::Divider);
        pieces.push(Piece::Gap(g.s(DIVIDER_AFTER)));
    }
    match kind {
        StatKind::GpuTemp => {
            if !joined {
                pieces.push(glyph(Glyph::StatGpu, GLYPH_PX, 1.0));
                pieces.push(Piece::Gap(g.s(GLYPH_GAP)));
            }
            pieces.push(glyph(Glyph::StatTemp, TEMP_GLYPH_PX, TEMP_OPACITY));
            pieces.push(Piece::Gap(g.s(TEMP_GAP)));
        }
        _ => {
            if let Some(component) = kind.glyph() {
                pieces.push(glyph(component, GLYPH_PX, 1.0));
                pieces.push(Piece::Gap(g.s(GLYPH_GAP)));
            }
        }
    }
    pieces
}

/// The width of a lead's pieces.
fn lead_width(g: &Geo, pieces: &[Piece]) -> i32 {
    pieces
        .iter()
        .map(|p| match p {
            Piece::Gap(w) => *w,
            Piece::Divider => g.s(DIVIDER_PX),
            Piece::Glyph { px, .. } => *px,
        })
        .sum()
}

/// The width of a graph's bars in window pixels.
fn spark_width(g: &Geo) -> i32 {
    let n = SPARK_BARS as i32;
    n * g.s(SPARK_BAR_PX) + (n - 1) * g.s(SPARK_GAP_PX)
}

/// The measured parts of one segment: what is left of its cell, and the cell's width.
struct Measured {
    lead: Vec<Piece>,
    lead_w: i32,
    cell_w: i32,
}

fn measure_segment(
    g: &Geo,
    measure: &dyn Measure,
    style: TextStyle,
    s: &StatSegment,
    (first, joined): (bool, bool),
) -> Measured {
    let lead = lead(g, s.kind, first, joined);
    let cell_w = if s.graph.is_some() {
        spark_width(g)
    } else {
        place(measure, &s.widest, style).map_or(0, |p| p.ink_w)
    };
    Measured {
        lead_w: lead_width(g, &lead),
        lead,
        cell_w,
    }
}

/// The measured segments of the item: the segment after the GPU's load is `joined` to it.
fn measure_all(
    g: &Geo,
    measure: &dyn Measure,
    style: TextStyle,
    segments: &[StatSegment],
) -> Vec<Measured> {
    let mut previous = None;
    segments
        .iter()
        .enumerate()
        .map(|(n, s)| {
            let joined = previous == Some(StatKind::Gpu);
            previous = Some(s.kind);
            measure_segment(g, measure, style, s, (n == 0, joined))
        })
        .collect()
}

/// Places the item in what the group has left: its plate goes into `areas`, its texts, glyphs and graphs are returned.
/// `None`: no segment, or no room (and then nothing after it fits either).
pub(super) fn item(
    g: &Geo,
    measure: &dyn Measure,
    style: TextStyle,
    cur: &mut Cursor,
    areas: &mut Vec<Area>,
    stats: &StatsInputs,
) -> Option<StatsPlaced> {
    if stats.segments.is_empty() {
        return None;
    }
    let parts = measure_all(g, measure, style, &stats.segments);
    let width = parts.iter().map(|m| m.lead_w + m.cell_w).sum::<i32>() + 2 * g.pad;
    let left = cur.take(width)?;
    areas.push(Area {
        item: Item::Stats,
        rect: g.plate(left, left + width),
    });
    // Measured only when a divider is placed: the line height costs a GDI call.
    let has_divider = parts.iter().any(|m| m.lead.contains(&Piece::Divider));
    let divider_h = if has_divider {
        divider_height(measure, style)
    } else {
        0
    };
    let mut placed = StatsPlaced {
        texts: Vec::new(),
        sparks: Vec::new(),
        glyphs: Vec::new(),
        divider: None,
    };
    let mut x = left + g.pad;
    for (s, m) in stats.segments.iter().zip(&parts) {
        let cell = place_lead(g, &mut placed, &m.lead, x, divider_h);
        place_cell(g, measure, style, &mut placed, s, (cell, m.cell_w));
        x = cell + m.cell_w;
    }
    Some(placed)
}

/// The height of the divider: its share of the text's line height, the image's height less its two paddings (`0` when
/// nothing can be measured).
fn divider_height(measure: &dyn Measure, style: TextStyle) -> i32 {
    let ink = measure
        .image("0", style)
        .map_or(0, |img| img[1] - 2 * TEXT_PAD);
    (ink * DIVIDER_SHARE + 50) / 100
}

/// Puts the glyphs and the divider of a lead from `x`; returns the `x` of the cell.
fn place_lead(
    g: &Geo,
    placed: &mut StatsPlaced,
    lead: &[Piece],
    mut x: i32,
    divider_h: i32,
) -> i32 {
    for piece in lead {
        match *piece {
            Piece::Gap(w) => x += w,
            Piece::Divider => {
                let w = g.s(DIVIDER_PX);
                let top = (g.strip_h - divider_h) / 2;
                placed.divider = (divider_h > 0).then_some(Rect {
                    left: x,
                    top,
                    right: x + w,
                    bottom: top + divider_h,
                });
                x += w;
            }
            Piece::Glyph { glyph, px, opacity } => {
                placed.glyphs.push(StatGlyph {
                    rect: g.glyph_box(x, px),
                    glyph,
                    opacity,
                });
                x += px;
            }
        }
    }
    x
}

/// Puts a segment's cell at `cell`: its bars, or its value right-aligned in `width`.
fn place_cell(
    g: &Geo,
    measure: &dyn Measure,
    style: TextStyle,
    placed: &mut StatsPlaced,
    s: &StatSegment,
    (cell, width): (i32, i32),
) {
    if let Some(bars) = s.graph {
        placed.sparks.push(spark_box(g, cell, bars));
    } else if let Some(p) = place(measure, &s.value, style) {
        // Right-aligned in the cell: a shorter text leaves the room at its left.
        let at = (cell + width - p.ink_w).max(cell);
        let opacity = if s.kind == StatKind::GpuTemp {
            TEMP_OPACITY
        } else {
            1.0
        };
        placed
            .texts
            .push(g.label_at(at, &p, &s.value, style, opacity));
    }
}

/// The box of a graph's bars at `x`, centred vertically in the strip.
fn spark_box(g: &Geo, x: i32, bars: [u8; SPARK_BARS]) -> SparkBox {
    let h = g.s(SPARK_H);
    let top = (g.strip_h - h) / 2;
    SparkBox {
        rect: Rect {
            left: x,
            top,
            right: x + spark_width(g),
            bottom: top + h,
        },
        bars,
        bar_w: g.s(SPARK_BAR_PX),
        gap: g.s(SPARK_GAP_PX),
    }
}
