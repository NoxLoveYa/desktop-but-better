//! Backdrop refresh: reading the bubble's rect out of the snapshot, installing a backdrop, the clean
//! refresh (hotkey, button, monitor change) and the drop refresh around the bubble.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use dbb_win::{
    clock::dwm_flush,
    dpi::per_monitor_v2,
    monitor::MonitorInfo,
    window::{Edges, HideMethod},
};

use crate::{
    capture::Region,
    cli::DropStyle,
    report::ms,
    running::{Backdrop, Running},
    win,
};

/// Safety margin around the bubble's rect that a drop refresh never takes from the new frame.
const EXCLUDE_MARGIN_PX: i32 = 2;
/// How far back the bubble's rects count as "where the bubble may be in the frame". A captured
/// frame can be a vblank or two older than the last move, so a drop right after a fast drag
/// excludes the recent positions too, not only the final one.
pub(super) const EXCLUDE_HISTORY: Duration = Duration::from_millis(250);
/// Rects within one bucket are united into one box (a drag makes hundreds of rects).
const EXCLUDE_BUCKET: Duration = Duration::from_millis(8);

/// Order of a clean refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefreshOrder {
    /// New frame rendered and presented before the uncloak.
    PresentFirst,
    /// The first version (new frame only after the uncloak), kept for before/after
    /// measurements in the self-test.
    Legacy,
}

/// Where the bubble's window has been recently, to know what a captured frame may have shown.
#[derive(Default)]
pub(super) struct RectHistory {
    entries: VecDeque<(Instant, Edges)>,
}

impl RectHistory {
    fn record(&mut self, rect: Edges) {
        let now = Instant::now();
        if self.entries.back().map(|e| e.1) != Some(rect) {
            self.entries.push_back((now, rect));
        } else if let Some(last) = self.entries.back_mut() {
            last.0 = now;
        }
        while self
            .entries
            .front()
            .is_some_and(|e| now.duration_since(e.0) > Duration::from_secs(2))
        {
            self.entries.pop_front();
        }
    }

    /// Boxes that cover every rect from the last `EXCLUDE_HISTORY` (and the newest rect
    /// whatever its age), one box per `EXCLUDE_BUCKET`.
    fn recent(&self) -> Vec<Edges> {
        let now = Instant::now();
        let mut out: Vec<(Instant, Edges)> = Vec::new();
        for (i, (t, r)) in self.entries.iter().enumerate() {
            let newest = i + 1 == self.entries.len();
            if !newest && now.duration_since(*t) > EXCLUDE_HISTORY {
                continue;
            }
            match out.last_mut() {
                Some((start, b)) if t.duration_since(*start) < EXCLUDE_BUCKET => {
                    *b = (b.0.min(r.0), b.1.min(r.1), b.2.max(r.2), b.3.max(r.3));
                }
                _ => out.push((*t, *r)),
            }
        }
        out.into_iter().map(|(_, r)| r).collect()
    }
}

impl Running {
    /// Snapshot mode: reads the bubble's rect out of the snapshot. `force` also repeats an
    /// identical read.
    pub(super) fn read_snapshot_region(&mut self, force: bool) {
        let Some(monitor) = self.snap.monitor() else {
            return;
        };
        let region = self.region_on(&monitor);
        if !force && self.last_read == Some(region) {
            return;
        }
        let spare = std::mem::take(&mut self.spare);
        if let Some(bgra) = self.snap.read(region, spare) {
            self.last_read = Some(region);
            self.install_backdrop(bgra, [region.w, region.h]);
        }
    }

    /// Makes `bgra` the backdrop: remember it on the CPU, put it on the GPU (unless the
    /// test card is showing) and redraw.
    pub(super) fn install_backdrop(&mut self, bgra: Vec<u8>, size: [u32; 2]) {
        if let Some(old) = self.backdrop.replace(Backdrop { bgra, size }) {
            self.spare = old.bgra;
        }
        self.backdrop_gen += 1;
        self.last_install = Instant::now();
        // A rebuilt scene was filled by `restore_backdrop` already: upload only once.
        let rebuilt = self.sync_bubble_size();
        // A flat test card (dark, light) is its own backdrop; everything else (the real look,
        // the probe) refracts the captured one.
        if !rebuilt && self.bubble.scene.size == size && self.settings.card.level().is_none() {
            if let Some(b) = &self.backdrop {
                self.bubble.scene.upload(&self.gfx, &b.bgra);
                self.bubble.scene.gen = self.backdrop_gen;
            }
        }
        self.scheme_measure();
        self.bubble.window.request_redraw();
    }

    /// Puts the right pixels into a fresh or changed backdrop texture: the test card, or
    /// the last backdrop if it fits.
    pub(super) fn restore_backdrop(&mut self) {
        let size = self.bubble.scene.size;
        if let Some(level) = self.settings.card.level() {
            let v = (level * 255.0).round() as u8;
            let flat = vec![v; (size[0] * size[1] * 4) as usize];
            self.bubble.scene.upload(&self.gfx, &flat);
            self.bubble.scene.gen = 0;
        } else if let Some(b) = &self.backdrop {
            if b.size == size {
                self.bubble.scene.upload(&self.gfx, &b.bgra);
                self.bubble.scene.gen = self.backdrop_gen;
            }
        }
    }

    /// Safety margin of the drop refresh. Rects are device pixels (per-monitor DPI v2); if the
    /// process were not aware, the window rect could be off by a scale step, so widen it.
    pub(super) fn exclude_margin(&self) -> i32 {
        if per_monitor_v2() {
            EXCLUDE_MARGIN_PX
        } else {
            EXCLUDE_MARGIN_PX + self.bubble.window.scale_factor().ceil() as i32
        }
    }

    /// Remembers where the bubble's window is now.
    pub(super) fn record_rect(&mut self) {
        if let Some(r) = win::window_rect(&self.bubble.window) {
            self.rects.record(r);
        }
    }

    /// Monitor-local regions the drop refresh must not take from the new frame: the bubble's
    /// window rect now and over the last moments, plus the margin.
    fn exclusion_regions(&mut self, monitor: &MonitorInfo) -> Vec<Region> {
        self.record_rect();
        let m = self.exclude_margin();
        self.rects
            .recent()
            .into_iter()
            .map(|(l, t, r, b)| Region {
                x: l - m - monitor.x,
                y: t - m - monitor.y,
                w: (r - l + 2 * m).max(0) as u32,
                h: (b - t + 2 * m).max(0) as u32,
            })
            .collect()
    }

    /// Clean refresh: takes the bubble off the screen, grabs the monitor without it, puts it
    /// back. Used by the hotkey, the button and a monitor change (`RefreshOrder::PresentFirst`):
    ///
    /// 1. The bubble's current frame is presented first, so the frame DWM holds is correct.
    /// 2. Cloak, `DwmFlush`, then a new capture session: its first frame is the screen without
    ///    the bubble. (A session started before the cloak let bubble pixels into the cache in
    ///    6 of 30 runs, see the drop test with `--drop-style clean`.)
    /// 3. The new backdrop is uploaded and the new frame presented while still cloaked, so the
    ///    first frame the owner sees after the uncloak is already the new one.
    ///
    /// The bubble is shown again whatever happens.
    pub(crate) fn refresh_backdrop(&mut self, why: &str) -> Option<Duration> {
        self.refresh_with(why, RefreshOrder::PresentFirst)
    }

    fn refresh_with(&mut self, why: &str, order: RefreshOrder) -> Option<Duration> {
        if self.live.is_some() {
            self.status = "live backdrop is always current; nothing to refresh".into();
            return None;
        }
        if !self.shown {
            return None;
        }
        let monitor = self.monitor_now()?;
        let window = self.bubble.window.clone();
        if order == RefreshOrder::PresentFirst {
            // The frame DWM holds while the bubble is gone must be the current one.
            self.render_bubble();
        }
        let started = Instant::now();
        let mut method = self.hide_method;
        if win::hide(&window, method).is_err() && method == HideMethod::Cloak {
            // Cloaking was refused: fall back to hiding for good.
            method = HideMethod::Hide;
            self.hide_method = method;
            let _ = win::hide(&window, method);
        }
        // Wait for DWM to compose without the bubble, then start the session: the first frame
        // of a new session is the screen as it is now. (A session started before the hide
        // cannot be trusted: DWM can still compose one frame with the bubble after the hide
        // call returned, and that frame would put bubble pixels into the cache.)
        for _ in 0..self.flushes {
            dwm_flush();
        }
        let grab = self.snap.grab(monitor);
        let grab = match order {
            RefreshOrder::PresentFirst => {
                if grab.is_ok() {
                    self.read_snapshot_region(true);
                    // The new frame is queued with DWM while the bubble is still cloaked, so
                    // the first frame the owner sees after the uncloak is the new one.
                    self.render_bubble();
                }
                let _ = win::show(&window, method);
                grab
            }
            RefreshOrder::Legacy => {
                let _ = win::show(&window, method);
                if grab.is_ok() {
                    self.read_snapshot_region(true);
                }
                grab
            }
        };
        let hidden = started.elapsed();

        match grab {
            Ok(info) => {
                let r = &mut self.refresh;
                r.count += 1;
                r.last_hidden = hidden;
                r.max_hidden = r.max_hidden.max(hidden);
                r.last_grab = info.total;
                r.method = method.name();
                self.status = format!(
                    "backdrop refreshed: bubble hidden {:.1} ms ({})",
                    ms(hidden),
                    method.name()
                );
                if why != "self-test" {
                    outln!(
                        "backdrop refresh ({why}): bubble hidden {:.1} ms with {}, grab {:.1} ms (frame wanted after {:.1} ms)",
                        ms(hidden),
                        method.name(),
                        ms(info.total),
                        ms(info.first_frame)
                    );
                }
            }
            Err(e) => self.status = format!("backdrop refresh failed (bubble shown again): {e}"),
        }
        self.panel_stats_changed();
        self.panel.window.request_redraw();
        Some(hidden)
    }

    /// Drop refresh: the bubble stays on screen the whole time. The monitor is grabbed with it
    /// visible and every pixel outside the bubble's rect (now and over the last moments, plus
    /// the margin) is taken from that frame; inside it the previous snapshot is kept, so no
    /// pixel of the bubble ever enters the cache. The pixels under the bubble are as old as
    /// the last time the bubble was elsewhere, which is the price of not hiding it.
    ///
    /// Falls back to the clean refresh when there is no clean snapshot of this monitor yet.
    fn refresh_around(&mut self, why: &str) -> bool {
        if self.live.is_some() || !self.shown {
            return false;
        }
        let Some(monitor) = self.monitor_now() else {
            return false;
        };
        if self.snap.monitor().map(|m| m.handle) != Some(monitor.handle) {
            return self.refresh_backdrop(why).is_some();
        }
        // The bubble has stopped: let DWM compose its final position before grabbing, so the
        // frame cannot show it somewhere else (the history covers the rest).
        dwm_flush();
        let keep = self.exclusion_regions(&monitor);
        let started = Instant::now();
        match self.snap.grab_around(monitor, &keep) {
            Ok(info) => {
                let r = &mut self.refresh;
                r.around_count += 1;
                r.last_around = info.total;
                self.status = format!(
                    "backdrop refreshed around the bubble in {:.1} ms (bubble never hidden)",
                    ms(started.elapsed())
                );
                outln!(
                    "backdrop refresh ({why}): around the bubble, {} excluded rect(s), grab {:.1} ms, bubble never hidden",
                    keep.len(),
                    ms(info.total)
                );
                self.read_snapshot_region(true);
            }
            Err(e) => {
                self.status = format!("drop refresh failed: {e}");
                return false;
            }
        }
        self.panel_stats_changed();
        self.panel.window.request_redraw();
        true
    }

    /// The end of a drag. A plain click (no move) does nothing.
    pub(super) fn end_drag(&mut self, moved: bool) {
        if !(moved && self.settings.auto_refresh_on_drop && self.live.is_none()) {
            return;
        }
        match self.drop_style {
            DropStyle::Around => {
                self.refresh_around("drop");
            }
            DropStyle::Clean => {
                self.refresh_with("drop", RefreshOrder::PresentFirst);
            }
            DropStyle::Legacy => {
                self.refresh_with("drop", RefreshOrder::Legacy);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_history_unites_a_bucket_and_keeps_the_newest_rect() {
        let mut h = RectHistory::default();
        // Three rects in the same instant (one bucket) become one box covering all three.
        h.record((0, 0, 10, 10));
        h.record((5, 5, 20, 20));
        h.record((30, 0, 40, 10));
        assert_eq!(h.recent(), vec![(0, 0, 40, 20)]);
        // An old rect drops out of the window, the newest stays whatever its age.
        let old = Instant::now() - Duration::from_secs(1);
        h.entries.clear();
        h.entries.push_back((old, (1, 1, 2, 2)));
        h.entries.push_back((old, (3, 3, 4, 4)));
        assert_eq!(h.recent(), vec![(3, 3, 4, 4)]);
    }
}
