//! What the stats popover shows, as data (`docs/status-items-extra.md` 6.5): for each available value its reading text, its
//! 60 samples of the last minute, and the scale they are drawn on; and the boxes of the bars of one graph. Pure.

use std::time::{Duration, Instant};

use dbb_win::stats::{Info, Sample, Support};

use super::layout::Section;
use super::{px, IRect};
use crate::stats;

/// The slots of a graph and how long each one is: the last minute.
pub const SLOTS: usize = 60;
pub const SLOT: Duration = Duration::from_secs(1);
/// The network graph's top is never lower than this (1 MB/s), so a trickle does not fill it.
const NET_FLOOR: f32 = 1024.0 * 1024.0;
/// The bottom of the temperature graph, in degrees Celsius.
const TEMP_FLOOR_C: f32 = 20.0;
/// The text of a reading that has not come yet.
const UNREAD: &str = "–";
/// Series of the network graph: the download, then the upload (drawn fainter).
pub const DOWN: usize = 0;
pub const UP: usize = 1;

/// The range a graph's values are drawn over: `min` is the bottom of the graph and `max` its top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    pub min: f32,
    pub max: f32,
}

impl Scale {
    pub const PERCENT: Scale = Scale {
        min: 0.0,
        max: 100.0,
    };

    /// 20 °C up to the temperature the driver reports as the GPU's maximum (or 100).
    pub fn temperature(top_c: f32) -> Scale {
        Scale {
            min: TEMP_FLOOR_C,
            max: top_c.max(TEMP_FLOOR_C + 1.0),
        }
    }

    /// 0 up to the highest value of the window (download or upload), at least 1 MB/s.
    pub fn network(series: &[Vec<Option<f32>>]) -> Scale {
        let top = series
            .iter()
            .flatten()
            .flatten()
            .fold(NET_FLOOR, |a, &v| a.max(v));
        Scale { min: 0.0, max: top }
    }

    /// Where `value` lies from the bottom (0) to the top (1) of the graph.
    pub fn fraction(&self, value: f32) -> f32 {
        ((value - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
    }
}

/// One block of the popover.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub section: Section,
    /// The reading on the right of the name (`12 %`).
    pub value: String,
    /// The line under the head: the GPU's adapter; empty for the others.
    pub sub: String,
    /// Each series' value per slot, the oldest slot first (one, or two for the network).
    pub series: Vec<Vec<Option<f32>>>,
    pub scale: Scale,
}

/// What the rows are made from.
pub struct Source<'a> {
    /// The samples, newest first.
    pub history: &'a [Sample],
    pub info: &'a Info,
    pub now: Instant,
    /// The bar's sampling interval (how long a sample stands for a slot without one).
    pub interval: Duration,
    pub fahrenheit: bool,
}

/// The blocks to show: every value whose source works, in order. A GPU value the GPU does not give is left out; so is the
/// network when the last three samples have no speed (it failed; the first reading only needs a second point).
pub fn rows(src: &Source<'_>) -> Vec<Row> {
    Section::ALL
        .into_iter()
        .filter(|&s| available(s, src))
        .map(|s| row(s, src))
        .collect()
}

fn available(section: Section, src: &Source<'_>) -> bool {
    match section {
        Section::Cpu | Section::Memory => true,
        Section::Gpu => src.info.gpu_load != Support::No,
        Section::Temperature => src.info.gpu_temp != Support::No,
        Section::Network => {
            src.history.len() < 3 || src.history.iter().take(3).any(|s| s.net_down.is_some())
        }
    }
}

fn row(section: Section, src: &Source<'_>) -> Row {
    let now = |f: fn(&Sample) -> Option<f32>| stats::current(src.history, src.now, src.interval, f);
    let (value, series, scale) = match section {
        Section::Cpu => (
            now(|s| s.cpu).map(stats::percent_line),
            vec![series(src, |s| s.cpu)],
            Scale::PERCENT,
        ),
        Section::Memory => {
            let used = stats::current(src.history, src.now, src.interval, |s| {
                s.ram_used.zip(s.ram_total)
            });
            (
                used.map(|(used, total)| stats::memory_line(used, total)),
                vec![series(src, memory_share)],
                Scale::PERCENT,
            )
        }
        Section::Gpu => (
            now(|s| s.gpu).map(stats::percent_line),
            vec![series(src, |s| s.gpu)],
            Scale::PERCENT,
        ),
        Section::Temperature => (
            now(|s| s.gpu_temp_c).map(|t| stats::temperature_line(t, src.fahrenheit)),
            vec![series(src, |s| s.gpu_temp_c)],
            Scale::temperature(src.info.temp_top_c()),
        ),
        Section::Network => {
            let speeds = stats::current(src.history, src.now, src.interval, |s| {
                s.net_down.zip(s.net_up)
            });
            let both = vec![
                series(src, |s| s.net_down.map(|v| v as f32)),
                series(src, |s| s.net_up.map(|v| v as f32)),
            ];
            let scale = Scale::network(&both);
            (
                speeds.map(|(down, up)| stats::network_line(down, up)),
                both,
                scale,
            )
        }
    };
    Row {
        section,
        value: value.unwrap_or_else(|| UNREAD.to_string()),
        sub: if section == Section::Gpu {
            src.info.gpu_name.clone()
        } else {
            String::new()
        },
        series,
        scale,
    }
}

fn memory_share(s: &Sample) -> Option<f32> {
    s.ram_used
        .zip(s.ram_total)
        .map(|(used, total)| stats::share(used, total))
}

/// The values of one series per slot, the oldest first; a gap, or a sample without the value, is `None`.
fn series(src: &Source<'_>, pick: fn(&Sample) -> Option<f32>) -> Vec<Option<f32>> {
    stats::slots(src.history, src.now, SLOTS, SLOT, src.interval)
        .into_iter()
        .map(|slot| slot.and_then(|i| pick(&src.history[i])))
        .collect()
}

/// The boxes of the bars of one series in `graph` (glass pixels): one per slot, `None` for a gap. A bar stands on the
/// graph's bottom edge, as high as its value's share of `scale` and at least a pixel; a slot is `graph`'s width over the
/// slot count, less a pixel's space to the next bar when the slot is wide enough.
pub fn bars(graph: IRect, values: &[Option<f32>], scale: Scale, dpi: u32) -> Vec<Option<IRect>> {
    let n = values.len().max(1) as i32;
    let pixel = px(1, dpi).max(1);
    values
        .iter()
        .enumerate()
        .map(|(i, value)| {
            let value = (*value)?;
            let (left, right) = (graph.w * i as i32 / n, graph.w * (i as i32 + 1) / n);
            let gap = if right - left > 2 * pixel { pixel } else { 0 };
            let height = ((scale.fraction(value) * graph.h as f32).round() as i32).max(pixel);
            Some(IRect {
                x: graph.x + left,
                y: graph.y + graph.h - height.min(graph.h),
                w: (right - left - gap).max(1),
                h: height.min(graph.h),
            })
        })
        .collect()
}
