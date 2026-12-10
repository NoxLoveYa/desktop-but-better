//! What the stats item holds (`docs/status-items-extra.md` 6.4): from the settings, what the bar shows of the last samples
//! (`crate::stats::Shown`, with the hysteresis) and what the GPU reports, the segments `compose` places. A stub of package
//! X1 for the text style: five values in their order, each with the widest text it can take. T3 adds the text formats of the
//! owner's locale (°F under the US system) and the graph segments (`StatSegment::graph`).

use dbb_config::TopBar;
use dbb_win::stats::{Info, Support};

use super::compose::{StatSegment, StatsInputs};
use crate::stats::Shown;

/// The text of a value that is not read yet.
const UNREAD: &str = "–";

/// The segments of the item, or `None` (no item): the setting is off, every value is off or unavailable, or the worker failed.
pub fn inputs(top: &TopBar, shown: &Shown, info: &Info) -> Option<StatsInputs> {
    if !top.stats || !info.available {
        return None;
    }
    let gpu = info.gpu_load != Support::No;
    let temp = info.gpu_temp != Support::No;
    let mut segments = Vec::new();
    if top.stats_cpu {
        segments.push(percent("CPU", shown.cpu));
    }
    if top.stats_ram {
        segments.push(percent("RAM", shown.ram));
    }
    if top.stats_gpu && gpu {
        segments.push(percent("GPU", shown.gpu));
    }
    if top.stats_gpu_temp && temp {
        segments.push(segment("", shown.temp_c.map(|t| format!("{t}°")), "100°"));
    }
    if top.stats_net {
        let speeds = shown.net.as_ref().map(|(d, u)| format!("↓{d} ↑{u}"));
        segments.push(segment("", speeds, "↓999M ↑999M"));
    }
    (!segments.is_empty()).then_some(StatsInputs { segments })
}

/// A percentage: `12%`, the widest `100%`.
fn percent(label: &str, value: Option<u8>) -> StatSegment {
    segment(label, value.map(|v| format!("{v}%")), "100%")
}

fn segment(label: &str, value: Option<String>, widest: &str) -> StatSegment {
    StatSegment {
        label: label.to_string(),
        value: value.unwrap_or_else(|| UNREAD.to_string()),
        widest: widest.to_string(),
        graph: None,
    }
}

#[cfg(test)]
mod tests;
