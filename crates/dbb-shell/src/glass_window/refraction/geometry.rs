//! Blur pinning and the region the source delivers: sizes of pieces, reach and growth, the strip, the frame delay and the
//! mean luma.

use std::time::Duration;

use dbb_win::{
    backdrop::{Rect, Region},
    monitor::MonitorInfo,
};

use super::GROW_STEP;
use crate::glass_window::{
    content::PieceData,
    look::{base_params, flatten, Look},
};

// --- blur pinning, region -----------------------------------------------------------------------------------------------

/// Sigma and decimation of a piece's blur, resolved at `pin` (the largest size the piece takes) and held for every size
/// in between.
pub fn pinned_blur(look: &Look, pin: [f32; 2], radius: f32, dpi: u32) -> (f32, u32) {
    let r = base_params(look, pin, radius, dpi).resolve();
    (r.sigma_px, r.decimation)
}

/// The size a piece's blur is pinned at: its bounds when it has them (the magnifying dock), else its own size.
pub(super) fn pin_size(p: &PieceData) -> [f32; 2] {
    let r = p.bounds.unwrap_or(p.rect);
    [r.w, r.h]
}

/// How far the backdrop must reach beyond the window for every piece: the draw margin of the largest glass plus what its
/// blur reads beyond the draw rect. 0 without glass.
pub(super) fn reach_px<'a>(
    look: &Look,
    pieces: impl IntoIterator<Item = &'a PieceData>,
    dpi: u32,
) -> u32 {
    pieces
        .into_iter()
        .filter_map(|p| {
            let big = pin_size(p);
            if !(big[0] >= 1.0 && big[1] >= 1.0) {
                return None;
            }
            let (sigma, decimation) = pinned_blur(look, big, p.radius, dpi);
            let base = base_params(look, big, p.radius, dpi);
            let r = if p.flat { flatten(base) } else { base }
                .with_blur(sigma, decimation)
                .resolve();
            Some(r.margin + r.blur_reach_px())
        })
        .max()
        .unwrap_or(0)
}

/// [`reach_px`] rounded up to a multiple of [`GROW_STEP`]: how many pixels the window grows on every side to make the
/// region the source delivers. 0 only without glass.
pub(super) fn grow_for<'a>(
    look: &Look,
    pieces: impl IntoIterator<Item = &'a PieceData>,
    dpi: u32,
) -> u32 {
    let reach = reach_px(look, pieces, dpi);
    if reach == 0 {
        return 0;
    }
    reach.div_ceil(GROW_STEP) * GROW_STEP
}

/// The window has glass for the mode machine: a piece with an area, or the piece it keeps its source for (`keep_glass`),
/// which holds the source through the moments when no piece is drawn.
pub(super) fn has_glass(pieces: &[PieceData], keep: Option<&PieceData>) -> bool {
    keep.is_some() || pieces.iter().any(|p| p.rect.w >= 1.0 && p.rect.h >= 1.0)
}

/// The pieces whose backdrop the scheme is measured from: every piece but those that lie wholly inside a flat panel (the
/// top bar's strip). The panel's rectangle already holds their pixels; read again as pieces of their own, a plate would
/// weigh its area twice and pull the mean toward the backdrop under the plates.
pub(super) fn luma_pieces(pieces: &[PieceData]) -> impl Iterator<Item = &PieceData> {
    let usable = |p: &PieceData| p.rect.w >= 1.0 && p.rect.h >= 1.0;
    let inside = |p: &PieceData, q: &PieceData| {
        let (a, b) = (
            crate::glass_window::look::Snapped::of(p.rect),
            crate::glass_window::look::Snapped::of(q.rect),
        );
        a.left >= b.left
            && a.top >= b.top
            && a.left + a.w <= b.left + b.w
            && a.top + a.h <= b.top + b.h
    };
    pieces.iter().filter(move |p| {
        usable(p) && (p.flat || !pieces.iter().any(|q| q.flat && usable(q) && inside(p, q)))
    })
}

/// The region of the virtual desktop for a window rectangle grown by `grow` on every side.
pub fn region_of(window: Rect, grow: u32) -> Region {
    let g = i32::try_from(grow).unwrap_or(0);
    Region {
        x: window.left - g,
        y: window.top - g,
        w: (window.width().max(1) as u32).saturating_add(2 * grow),
        h: (window.height().max(1) as u32).saturating_add(2 * grow),
    }
}

/// `monitor` cut to the strip a window along its top edge covers: the rows from the monitor's top to the window's bottom.
/// The source's valid rectangle (`dbb_win::backdrop::geometry::valid_rect`) is then that strip, and what lies below it
/// (the title bars and tab strips of maximised windows, which the blur would reach) is the repeated last row: it is
/// neither copied nor looked at by the pixel gate, so a change there does not wake the bar.
pub fn clamp_to_strip(monitor: MonitorInfo, window: Rect) -> MonitorInfo {
    let bottom = window
        .bottom
        .clamp(monitor.y, monitor.y.saturating_add(monitor.h as i32));
    MonitorInfo {
        h: (bottom - monitor.y) as u32,
        ..monitor
    }
}

/// One compositor frame of a display with `refresh_hz` (60 when it is not known, never slower than 30), plus 2 ms: how
/// long the DWM sprites and the overlay wait for each other at a hand-over (docs/shell-design.md 5.4).
pub fn frame_delay_for(refresh_hz: u32) -> Duration {
    let hz = if refresh_hz == 0 {
        60
    } else {
        refresh_hz.max(30)
    };
    Duration::from_micros(1_000_000 / u64::from(hz) + 2_000)
}

/// A window that is off the screen is paused like one under a fullscreen app (option B shows, the source is suspended).
pub(super) fn paused(fullscreen: bool, hidden: bool) -> bool {
    fullscreen || hidden
}

/// The mean luma of several pieces, each weighted by its area. `None` without a sample.
pub fn combine_luma(samples: &[(f32, f32)]) -> Option<f32> {
    let weight: f32 = samples.iter().map(|(_, w)| *w).sum();
    (weight > 0.0).then(|| samples.iter().map(|(l, w)| l * w).sum::<f32>() / weight)
}
