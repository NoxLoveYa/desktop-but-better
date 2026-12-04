//! [`ThumbnailMirror`], the live backdrop source: the DWM-thumbnail mirror (M2 in
//! `docs/live-backdrop.md`).
//!
//! A window of ours sits directly under the glass, covers the region (glass + draw margin + blur
//! reach), is filled by DWM with one thumbnail per window behind the region
//! ([`ThumbTracker`], kept in z-order by WinEvents) and is captured alone with `CreateForWindow`
//! ([`WindowFeed`]). The glass is above the mirror, so it is never in the mirror's pixels: no
//! feedback, no display affinity.
//!
//! This file owns the source's life: the window ([`mirror_window`](super::mirror_window) makes it)
//! in its place in the z-order and hidden as [`HideMode`] says, the tracker thread and the capture
//! session.

use std::{sync::Arc, time::Duration};

use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        DestroyWindow, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, LWA_ALPHA,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE,
    },
};

use super::{
    error::{win32, BackdropError, Result},
    fidelity::hwnd as hwnd_of,
    feed::WindowFeed,
    frame::BackdropFrame,
    geometry::Region,
    mirror_window::{create_window, position},
    options::MirrorOptions,
    share::{GpuHandles, RingStats},
    source::{BackdropSource, HideMode, SourceContext, SourceCounters, Wake},
    tap::FrameTap,
    tracker::{Command, ThumbTracker, TrackerShared, TrackerStats},
    win_events::WinEventWatcher,
};
use crate::{
    clock::dwm_flush,
    monitor::MonitorInfo,
    window::{hide, HideMethod},
};

/// How long the source waits for the tracker to finish a command.
const ACK_TIMEOUT: Duration = Duration::from_millis(500);

/// A change of size needs a new capture session; a pure move does not.
fn is_resize(old: Region, new: Region) -> bool {
    (old.w, old.h) != (new.w, new.h)
}
/// The thumbnail mirror's tracker thread and what it shares.
struct Tracking {
    watcher: WinEventWatcher,
    shared: Arc<TrackerShared>,
}

/// What a capture session needs again when it is restarted.
struct FeedConfig {
    monitor: MonitorInfo,
    wake: Wake,
    gpu: Option<GpuHandles>,
    tap: Option<Arc<dyn FrameTap>>,
}

/// The thumbnail mirror: mirror window + thumbnails + window capture.
pub struct ThumbnailMirror {
    hide: HideMode,
    hwnd: Option<HWND>,
    glass: isize,
    region: Region,
    tracking: Option<Tracking>,
    feed: Option<WindowFeed>,
    feed_config: Option<FeedConfig>,
    counters: Arc<SourceCounters>,
    /// Acknowledged commands sent to the tracker so far.
    tracker_commands: u64,
}

impl Default for ThumbnailMirror {
    fn default() -> Self {
        Self::new()
    }
}

impl ThumbnailMirror {
    /// A mirror that is not started yet.
    pub fn new() -> Self {
        Self {
            hide: HideMode::default(),
            hwnd: None,
            glass: 0,
            region: Region {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
            tracking: None,
            feed: None,
            feed_config: None,
            counters: Arc::new(SourceCounters::default()),
            tracker_commands: 0,
        }
    }

    /// What the GPU ring counted; `None` on the CPU path or while no session runs.
    pub fn ring_stats(&self) -> Option<RingStats> {
        self.feed.as_ref()?.ring_stats()
    }

    /// The tracker's counters; `None` before `start`.
    pub fn tracker_stats(&self) -> Option<&TrackerStats> {
        self.tracking.as_ref().map(|t| &t.shared.stats)
    }

    /// What the tracker shares with the source (counters, the window list, the animation clock);
    /// `None` before `start`.
    pub fn tracker(&self) -> Option<Arc<TrackerShared>> {
        self.tracking.as_ref().map(|t| t.shared.clone())
    }

    /// The mirror window (`HWND` as an integer); `None` before `start` and after `stop`.
    pub fn window(&self) -> Option<isize> {
        self.hwnd.map(|h| h.0 as isize)
    }

    /// The tracker's WinEvent callback counters; `None` before `start`.
    pub fn event_stats(&self) -> Option<Arc<super::win_events::EventStats>> {
        self.tracking.as_ref().map(|t| t.watcher.stats.clone())
    }

    /// Starts a capture session on the mirror window.
    fn start_feed(&mut self) -> Result<()> {
        let (Some(hwnd), Some(cfg)) = (self.hwnd, self.feed_config.as_ref()) else {
            return Err(BackdropError::NotStarted);
        };
        let feed = WindowFeed::start(
            hwnd.0 as isize,
            self.region,
            cfg.monitor,
            cfg.wake.clone(),
            self.counters.clone(),
            cfg.gpu.clone(),
            cfg.tap.clone(),
        )?;
        self.feed = Some(feed);
        Ok(())
    }

    /// Stops the capture session.
    fn stop_feed(&mut self) {
        if let Some(mut feed) = self.feed.take() {
            feed.stop();
        }
    }

    /// Stacks the mirror directly below the glass without moving or activating either.
    fn stack_under_glass(&self) {
        let Some(hwnd) = self.hwnd else {
            return;
        };
        // SAFETY: plain call with window handles by value; a stale handle makes it fail.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(hwnd_of(self.glass)),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
    }

    /// Posts a command the tracker acknowledges and waits for it. False when it did not finish in
    /// time.
    fn command_and_wait(&mut self, command: Command) -> bool {
        let Some(t) = self.tracking.as_ref() else {
            return true;
        };
        t.watcher.post(command.code());
        self.tracker_commands += 1;
        t.shared.wait_ack(self.tracker_commands, ACK_TIMEOUT)
    }

    /// The tracker thread: WinEvent hooks and the thumbnails.
    fn start_tracking(&mut self, ctx: &SourceContext, hwnd: isize, region: Region) -> Result<()> {
        let options: MirrorOptions = ctx.options.clone();
        let refresh_hz = ctx.monitor.refresh_hz;
        let shared = Arc::new(TrackerShared::new(region));
        let mut own = ctx.own_windows.clone();
        own.push(ctx.glass_hwnd);
        own.push(hwnd);
        let thread_shared = shared.clone();
        let watcher = WinEventWatcher::start(move || {
            let mut tracker = ThumbTracker::new(hwnd, own, region, thread_shared, options, refresh_hz);
            Ok(move |event| tracker.handle(event))
        })?;
        self.tracking = Some(Tracking { watcher, shared });
        Ok(())
    }

    fn start_inner(&mut self, ctx: &SourceContext, region: Region) -> Result<()> {
        let hwnd = create_window(region, ctx.hide)?;
        self.hwnd = Some(hwnd);
        // Show it below the glass (which is still hidden), full opacity: the layered attribute
        // is what makes the window drawn at all.
        self.stack_under_glass();
        // SAFETY: plain calls on the window just created.
        unsafe { SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA) }
            .map_err(win32("SetLayeredWindowAttributes"))?;
        // SAFETY: as above; the return value is the previous visibility, not an error.
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        self.stack_under_glass();
        if ctx.hide == HideMode::Cloak {
            hide(hwnd, HideMethod::Cloak).map_err(|_| BackdropError::Unsupported("DWMWA_CLOAK"))?;
        }
        dwm_flush();
        self.start_tracking(ctx, hwnd.0 as isize, region)?;
        dwm_flush();
        self.feed_config = Some(FeedConfig {
            monitor: ctx.monitor,
            wake: ctx.wake.clone(),
            gpu: ctx.gpu.clone(),
            tap: ctx.tap.clone(),
        });
        self.start_feed()
    }
}

impl BackdropSource for ThumbnailMirror {
    fn name(&self) -> &'static str {
        "mirror-thumbs"
    }

    fn start(&mut self, ctx: &SourceContext, region: Region) -> Result<()> {
        self.hide = ctx.hide;
        self.glass = ctx.glass_hwnd;
        self.region = region;
        let started = self.start_inner(ctx, region);
        if started.is_err() {
            // Do not leave a half-made mirror window or hook thread behind.
            self.stop();
        }
        started
    }

    fn region(&self) -> Region {
        self.region
    }

    /// Moves (and resizes) the mirror window and tells the tracker, which lays the thumbnails out
    /// for the new region.
    ///
    /// * **Same size (a move)**: the capture session and the ring stay (the capture is of the
    ///   mirror window, so its content follows the window); no `DwmFlush`. Frames carry the region
    ///   they were captured for: frames captured before the thumbnails were laid out keep the old
    ///   region (the owner drops them as stale), later ones get the new one.
    /// * **New size**: a new capture session (the GPU ring's textures have the size of the
    ///   region), started after one `DwmFlush`. The next frame has the new region.
    fn set_region(&mut self, region: Region) -> Result<()> {
        if region == self.region {
            return Ok(());
        }
        let resized = is_resize(self.region, region);
        self.region = region;
        let Some(hwnd) = self.hwnd else {
            return Ok(());
        };
        let (x, y) = position(region, self.hide);
        let flags = if resized {
            SWP_NOACTIVATE
        } else {
            SWP_NOACTIVATE | SWP_NOSIZE
        };
        // SAFETY: plain call with window handles by value.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(hwnd_of(self.glass)),
                x,
                y,
                region.w as i32,
                region.h as i32,
                flags,
            )
        };
        if let Some(t) = self.tracking.as_ref() {
            *t.shared.region.lock().unwrap_or_else(|p| p.into_inner()) = region;
        }
        self.command_and_wait(Command::Region);
        if self.feed.is_none() {
            // Suspended: `resume` starts a session for `self.region`.
            return Ok(());
        }
        if resized {
            self.stop_feed();
            // The thumbnails reach the mirror at the next DWM frame: a session that starts before
            // that would deliver an empty first frame.
            dwm_flush();
            self.start_feed()?;
        } else if let Some(feed) = self.feed.as_ref() {
            feed.set_region(region);
        }
        Ok(())
    }

    fn take(&mut self) -> Option<BackdropFrame> {
        self.feed.as_mut()?.take()
    }

    fn recycle(&mut self, bgra: Vec<u8>) {
        if let Some(feed) = self.feed.as_mut() {
            feed.recycle(bgra);
        }
    }

    fn suspend(&mut self) {
        // The capture session first (no more frames, the pool thread is gone when it returns),
        // then the thumbnails: with nothing registered DWM has nothing to update for the mirror.
        self.stop_feed();
        self.command_and_wait(Command::Pause);
    }

    fn resume(&mut self) -> Result<()> {
        if self.feed.is_some() {
            return Ok(());
        }
        if self.tracking.is_some() {
            self.command_and_wait(Command::Resume);
            // The thumbnails reach the mirror at the next DWM frame: a session that starts
            // before that would deliver an empty first frame.
            dwm_flush();
        }
        self.start_feed()
    }

    fn counters(&self) -> Arc<SourceCounters> {
        self.counters.clone()
    }

    fn glass_raised(&mut self) {
        self.stack_under_glass();
        if let Some(t) = self.tracking.as_ref() {
            // Which windows are below the mirror may have changed.
            t.watcher.post(Command::Rebuild.code());
        }
    }

    fn stop(&mut self) {
        self.stop_feed();
        if let Some(mut t) = self.tracking.take() {
            t.watcher.stop();
        }
        if let Some(hwnd) = self.hwnd.take() {
            // SAFETY: the window was created by this source, on this thread.
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }
}

impl Drop for ThumbnailMirror {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_change_of_size_needs_a_new_session() {
        let a = Region { x: 0, y: 0, w: 300, h: 60 };
        assert!(!is_resize(a, Region { x: 50, y: -8, ..a }));
        assert!(is_resize(a, Region { w: 301, ..a }));
        assert!(is_resize(a, Region { h: 59, ..a }));
    }

    #[test]
    fn a_source_that_is_not_started_has_nothing_to_deliver_or_stop() {
        let mut mirror = ThumbnailMirror::new();
        assert_eq!(mirror.name(), "mirror-thumbs");
        assert!(mirror.take().is_none());
        assert!(mirror.ring_stats().is_none() && mirror.tracker_stats().is_none());
        assert!(matches!(mirror.start_feed(), Err(BackdropError::NotStarted)));
        // Without a window a region change only remembers the region; stopping twice is fine.
        let region = Region { x: 1, y: 2, w: 3, h: 4 };
        assert!(mirror.set_region(region).is_ok());
        assert_eq!(mirror.region(), region);
        mirror.stop();
        mirror.stop();
    }
}
