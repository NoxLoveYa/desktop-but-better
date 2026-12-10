//! What the stats item holds (`docs/status-items-extra.md` 6.4): from the settings, what the bar shows of the last samples
//! (`crate::stats::Shown`, with the hysteresis) and what the GPU reports, the segments `compose` places.
//!
//! Text style: one segment per value in the order CPU, memory, GPU, GPU temperature, network, each with the widest text it can
//! take (the cell's width, never the value's); `compose` draws the glyph of each kind. The temperature is in °F when
//! `top_bar.stats_temp_unit` says so. Graph
//! style: the percentages become a row of [`SPARK_BARS`] small bars of the last samples; the temperature and the network stay
//! text.

use dbb_config::{StatsStyle, StatsTempUnit, TopBar};
use dbb_win::stats::{Info, Sample, Support};

use super::compose::{StatKind, StatSegment, StatsInputs, SPARK_BARS};
use crate::stats::{self, Shown};

/// The text of a value that is not read yet.
const UNREAD: &str = "–";
/// The widest percentage, which sets the cell of CPU, memory and GPU.
const WIDEST_PERCENT: &str = "100%";
/// The widest network text.
const WIDEST_NET: &str = "↓999M ↑999M";

/// The segments of the item, or `None` (no item): the setting is off, every value is off or unavailable, or the worker failed.
pub fn inputs(top: &TopBar, shown: &Shown, info: &Info) -> Option<StatsInputs> {
    // The graphs need the last samples; the text style does not read them.
    let history = if top.stats_style == StatsStyle::Graph {
        dbb_win::stats::history()
    } else {
        Vec::new()
    };
    segments(top, shown, info, &history)
}

/// [`inputs`] with the samples given (`history`: newest first, read only in graph style).
fn segments(top: &TopBar, shown: &Shown, info: &Info, history: &[Sample]) -> Option<StatsInputs> {
    if !top.stats || !info.available {
        return None;
    }
    let fahrenheit = top.stats_temp_unit == StatsTempUnit::Fahrenheit;
    let graph = top.stats_style == StatsStyle::Graph;
    let gpu = info.gpu_load != Support::No;
    let temp = info.gpu_temp != Support::No;
    let percent = |kind: StatKind, value: Option<u8>, pick: fn(&Sample) -> Option<f32>| {
        let mut s = percent_segment(kind, value);
        s.graph = graph.then(|| spark_bars(history, pick));
        s
    };
    let mut segments = Vec::new();
    if top.stats_cpu {
        segments.push(percent(StatKind::Cpu, shown.cpu, |s| s.cpu));
    }
    if top.stats_ram {
        segments.push(percent(StatKind::Ram, shown.ram, |s| {
            s.ram_used
                .zip(s.ram_total)
                .map(|(used, total)| stats::share(used, total))
        }));
    }
    if top.stats_gpu && gpu {
        segments.push(percent(StatKind::Gpu, shown.gpu, |s| s.gpu));
    }
    if top.stats_gpu_temp && temp {
        let text = shown.temp_c.map(|t| stats::temperature(t, fahrenheit));
        segments.push(segment(
            StatKind::GpuTemp,
            text,
            stats::temperature_widest(fahrenheit),
            None,
        ));
    }
    if top.stats_net {
        let speeds = shown.net.as_ref().map(|(d, u)| stats::network(d, u));
        segments.push(segment(StatKind::Net, speeds, WIDEST_NET, None));
    }
    (!segments.is_empty()).then_some(StatsInputs { segments })
}

/// A percentage: `12%`, the widest `100%`.
fn percent_segment(kind: StatKind, value: Option<u8>) -> StatSegment {
    segment(kind, value.map(stats::percent), WIDEST_PERCENT, None)
}

fn segment(
    kind: StatKind,
    value: Option<String>,
    widest: &str,
    graph: Option<[u8; SPARK_BARS]>,
) -> StatSegment {
    StatSegment {
        kind,
        value: value.unwrap_or_else(|| UNREAD.to_string()),
        widest: widest.to_string(),
        graph,
    }
}

/// The bars of a graph: the last [`SPARK_BARS`] readings of `pick`, the oldest on the left, each 0 to 100. A missing reading,
/// and the bars before the first sample, are 0.
fn spark_bars(history: &[Sample], pick: fn(&Sample) -> Option<f32>) -> [u8; SPARK_BARS] {
    let mut bars = [0u8; SPARK_BARS];
    for (bar, sample) in bars.iter_mut().rev().zip(history) {
        *bar = pick(sample).map_or(0, |v| v.round().clamp(0.0, 100.0) as u8);
    }
    bars
}

#[cfg(test)]
mod tests;
