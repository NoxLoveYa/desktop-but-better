//! The GPU numbers of `DBB_TRACE` (docs/gpu-pass.md), printed once a second by the trace thread:
//!
//! * per glass window: frames presented, frames timed, GPU time per frame and per pass (timestamp queries, one frame
//!   late), backdrop copies, the canvas size;
//! * per refraction source: what the capture delivered, what it published, and what it dropped as unchanged;
//! * per mirror: the DWM thumbnails showing and the pixels they cover ([`dbb_win::backdrop::thumbs::readings`]).
//!
//! Nothing here runs without `DBB_TRACE`: the callers check [`super::enabled`] first.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, Weak};

use dbb_win::backdrop::{thumbs, SourceCounters};

/// What one window drew since the last report.
#[derive(Default)]
struct Window {
    canvas: [u32; 2],
    frames: u32,
    copies: u32,
    /// Frames whose GPU time was read, and the sum of their pass times by pass, in encode order.
    timed: u32,
    passes: Vec<(Arc<str>, f64)>,
    /// The longest sum of a timed frame's passes.
    worst_us: f64,
}

/// The counters of a source as they were at the last report.
struct Watched {
    window: isize,
    counters: Weak<SourceCounters>,
    last: [u64; 6],
}

static WINDOWS: Mutex<BTreeMap<isize, Window>> = Mutex::new(BTreeMap::new());
static SOURCES: Mutex<Vec<Watched>> = Mutex::new(Vec::new());
/// The thumbnail readings of the last report, to print a line only when something changed (and every ten seconds).
static LAST_THUMBS: Mutex<Vec<thumbs::ThumbReading>> = Mutex::new(Vec::new());

/// A frame was presented by `window` onto a canvas of `canvas` px; `copied` when it carried a backdrop copy.
pub fn present(window: isize, canvas: [u32; 2], copied: bool) {
    if let Ok(mut all) = WINDOWS.lock() {
        let w = all.entry(window).or_default();
        w.canvas = canvas;
        w.frames += 1;
        w.copies += u32::from(copied);
    }
}

/// The GPU time of the passes of one frame of `window`, in microseconds, in encode order.
pub fn pass_times(window: isize, times: &[(Arc<str>, f64)]) {
    if times.is_empty() {
        return;
    }
    if let Ok(mut all) = WINDOWS.lock() {
        let w = all.entry(window).or_default();
        w.timed += 1;
        if w.passes.len() != times.len() || w.passes.iter().zip(times).any(|(a, b)| a.0 != b.0) {
            w.passes = times.iter().map(|(n, _)| (n.clone(), 0.0)).collect();
        }
        for (slot, (_, us)) in w.passes.iter_mut().zip(times) {
            slot.1 += us;
        }
        w.worst_us = w.worst_us.max(times.iter().map(|(_, us)| us).sum());
    }
}

/// Lists the counters of the source of `window` for the per-second report (until the source is dropped).
pub fn watch_source(window: isize, counters: &Arc<SourceCounters>) {
    if let Ok(mut all) = SOURCES.lock() {
        all.retain(|w| w.counters.strong_count() > 0 && w.window != window);
        all.push(Watched {
            window,
            counters: Arc::downgrade(counters),
            last: counters_now(counters),
        });
    }
}

fn counters_now(c: &SourceCounters) -> [u64; 6] {
    let o = Ordering::Relaxed;
    [
        c.os_frames.load(o),
        c.published.load(o),
        c.clean.load(o),
        c.unchanged.load(o),
        c.recheck_skipped.load(o),
        c.skipped.load(o),
    ]
}

/// The lines of this second (the trace thread).
pub(crate) fn report(seconds: u32) -> Vec<String> {
    let mut lines = Vec::new();
    let windows = WINDOWS
        .lock()
        .map(|mut m| std::mem::take(&mut *m))
        .unwrap_or_default();
    for (hwnd, w) in windows.iter().filter(|(_, w)| w.frames > 0 || w.timed > 0) {
        lines.push(window_line(*hwnd, w));
    }
    if let Ok(mut all) = SOURCES.lock() {
        all.retain(|w| w.counters.strong_count() > 0);
        for w in all.iter_mut() {
            let Some(c) = w.counters.upgrade() else {
                continue;
            };
            let now = counters_now(&c);
            let d: Vec<u64> = now.iter().zip(w.last).map(|(n, l)| n - l.min(*n)).collect();
            w.last = now;
            if d.iter().any(|n| *n > 0) {
                lines.push(format!(
                    "gpu source {:#x}: os-frames={} published={} clean={} same-pixels={} unchecked={} skipped={}",
                    w.window, d[0], d[1], d[2], d[3], d[4], d[5]
                ));
            }
        }
    }
    let thumbs_now = thumbs::readings();
    if let Ok(mut last) = LAST_THUMBS.lock() {
        if *last != thumbs_now || seconds.is_multiple_of(10) {
            for r in &thumbs_now {
                lines.push(format!(
                    "gpu thumbs mirror {:#x}: registered={} shown={} source={:.2} Mpx dest={:.2} Mpx",
                    r.mirror,
                    r.registered,
                    r.shown,
                    r.source_area as f64 / 1e6,
                    r.dest_area as f64 / 1e6
                ));
            }
            *last = thumbs_now;
        }
    }
    lines
}

fn window_line(hwnd: isize, w: &Window) -> String {
    let timed = f64::from(w.timed.max(1));
    let total: f64 = w.passes.iter().map(|(_, us)| us).sum::<f64>() / timed;
    let per_pass = w
        .passes
        .iter()
        .map(|(n, us)| format!("{n} {:.0}", us / timed))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "gpu window {hwnd:#x}: canvas {}x{} presents={} backdrop-copies={} timed={} gpu={total:.0} us/frame (worst {:.0}) [{per_pass}]",
        w.canvas[0], w.canvas[1], w.frames, w.copies, w.timed, w.worst_us
    )
}
