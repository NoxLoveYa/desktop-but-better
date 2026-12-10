//! The stats item of the right group (`docs/status-items-extra.md` 6.4): one segment per value, each a dimmed label and a
//! value in a cell as wide as the widest text the value can take, so a tick never changes the item's width and never moves
//! the items around it. A graph segment has a row of small bars in the cell instead of the text.

use dbb_win::text::TextStyle;

use super::fit::Cursor;
use super::{place, Area, Geo, Item, Label, Measure};
use crate::bar::Rect;
use crate::top_bar::style::TITLE_OPACITY;

/// The bars of a graph segment (the last samples, oldest first).
pub const SPARK_BARS: usize = 10;
/// A bar's width and the space between two bars, at 100 %.
const SPARK_BAR_PX: i32 = 2;
const SPARK_GAP_PX: i32 = 1;
/// The height of a graph's box, at 100 %.
const SPARK_H: i32 = 14;
/// Between two segments, and between a label and its value, at 100 %.
const SEGMENT_GAP: i32 = 8;
const LABEL_GAP: i32 = 3;

/// One value of the item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatSegment {
    /// The dimmed label (`CPU`); empty for a value without one (the temperature).
    pub label: String,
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

/// Where the item's texts and graphs are, window pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct StatsPlaced {
    /// Labels (dimmed) and values, in order. A text that cannot be measured is left out.
    pub texts: Vec<Label>,
    pub sparks: Vec<SparkBox>,
}

/// The width of a graph's bars in window pixels.
fn spark_width(g: &Geo) -> i32 {
    let n = SPARK_BARS as i32;
    n * g.s(SPARK_BAR_PX) + (n - 1) * g.s(SPARK_GAP_PX)
}

/// The measured parts of one segment: the label, and the width of its cell.
struct Measured {
    label: Option<super::Placed>,
    label_w: i32,
    cell_w: i32,
}

fn measure_segment(g: &Geo, measure: &dyn Measure, style: TextStyle, s: &StatSegment) -> Measured {
    let label = (!s.label.is_empty())
        .then(|| place(measure, &s.label, style))
        .flatten();
    let label_w = label.map_or(0, |p| p.ink_w + g.s(LABEL_GAP));
    let cell_w = if s.graph.is_some() {
        spark_width(g)
    } else {
        place(measure, &s.widest, style).map_or(0, |p| p.ink_w)
    };
    Measured {
        label,
        label_w,
        cell_w,
    }
}

/// Places the item in what the group has left: its plate goes into `areas`, its texts and graphs are returned. `None`: no
/// segment, or no room (and then nothing after it fits either).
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
    let parts: Vec<Measured> = stats
        .segments
        .iter()
        .map(|s| measure_segment(g, measure, style, s))
        .collect();
    let gaps = g.s(SEGMENT_GAP) * (parts.len() as i32 - 1);
    let width = parts.iter().map(|m| m.label_w + m.cell_w).sum::<i32>() + gaps + 2 * g.pad;
    let left = cur.take(width)?;
    areas.push(Area {
        item: Item::Stats,
        rect: g.plate(left, left + width),
    });
    let mut placed = StatsPlaced {
        texts: Vec::new(),
        sparks: Vec::new(),
    };
    let mut x = left + g.pad;
    for (s, m) in stats.segments.iter().zip(&parts) {
        if let Some(p) = m.label {
            placed
                .texts
                .push(g.label_at(x, &p, &s.label, style, TITLE_OPACITY));
        }
        let cell = x + m.label_w;
        match s.graph {
            Some(bars) => placed.sparks.push(spark_box(g, cell, bars)),
            None => {
                if let Some(p) = place(measure, &s.value, style) {
                    // Right-aligned in the cell: a shorter text leaves the room at its left.
                    let at = (cell + m.cell_w - p.ink_w).max(cell);
                    placed.texts.push(g.label_at(at, &p, &s.value, style, 1.0));
                }
            }
        }
        x = cell + m.cell_w + g.s(SEGMENT_GAP);
    }
    Some(placed)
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
