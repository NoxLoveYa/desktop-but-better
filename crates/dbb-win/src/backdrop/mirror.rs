//! [`ThumbnailMirror`], the live backdrop source: the DWM-thumbnail mirror (M2 in
//! `docs/live-backdrop.md`).
//!
//! A window of ours sits directly under the glass, covers the region (glass + draw margin + blur
//! reach), is filled by DWM with one thumbnail per window behind the region
//! ([`ThumbTracker`], kept in z-order by WinEvents) and is captured alone with `CreateForWindow`
//! ([`WindowFeed`]). The glass is above the mirror, so it is never in the mirror's pixels: no
//! feedback, no display affinity.
//!
//! This file owns the window: its styles, its place in the z-order and how it is hidden
//! ([`HideMode`]).

use std::{sync::Arc, time::Duration};

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, LoadCursorW, RegisterClassExW,
            SetLayeredWindowAttributes, SetWindowPos, ShowWindow, IDC_ARROW, LWA_ALPHA,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE, WM_ERASEBKGND,
            WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
            WS_POPUP,
        },
    },
};

use super::{
    error::{win32, BackdropError, Result},
    fidelity::hwnd as hwnd_of,
    feed::WindowFeed,
    frame::BackdropFrame,
    geometry::Region,
    share::{GpuHandles, RingStats},
    source::{BackdropSource, HideMode, SourceContext, SourceCounters, Wake},
    tracker::{Command, ThumbTracker, TrackerShared, TrackerStats},
    win_events::WinEventWatcher,
};
use crate::{
    clock::dwm_flush,
    monitor::MonitorInfo,
    window::{hide, HideMethod},
};

/// `HTTRANSPARENT`: the hit test passes to the window below.
const HTTRANSPARENT: isize = -1;
/// `MA_NOACTIVATE`: a click does not activate the window.
const MA_NOACTIVATE: isize = 3;

/// Where "off every monitor" is.
const OFFSCREEN: i32 = -30_000;

/// How long the source waits for the tracker to finish a command.
const ACK_TIMEOUT: Duration = Duration::from_millis(500);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // The mirror never takes input: the window itself hands every click to what is below.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Where the mirror window goes for `region`.
fn position(region: Region, hide: HideMode) -> (i32, i32) {
    if hide == HideMode::Offscreen {
        (OFFSCREEN, OFFSCREEN)
    } else {
        (region.x, region.y)
    }
}

/// A change of size needs a new capture session; a pure move does not.
fn is_resize(old: Region, new: Region) -> bool {
    (old.w, old.h) != (new.w, new.h)
}

/// The mirror window, created on the calling (UI) thread: no redirection bitmap (the thumbnails
/// are its only content), layered and click-through (the system hit test skips the window
/// altogether, also for windows of other threads: `HTTRANSPARENT` from the window procedure only
/// reaches windows of the same thread).
fn create_window(region: Region, hide: HideMode) -> Result<HWND> {
    // SAFETY: a plain call; null asks for this process's module.
    let instance = unsafe { GetModuleHandleW(None) }.map_err(win32("GetModuleHandleW"))?;
    let class_name = wide("dbb-backdrop-mirror");
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        // SAFETY: a plain call loading a system cursor.
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    // SAFETY: `class` points at live strings. Registering twice fails with "class exists": harmless.
    unsafe { RegisterClassExW(&class) };
    let ex = WS_EX_TOPMOST
        | WS_EX_TOOLWINDOW
        | WS_EX_NOACTIVATE
        | WS_EX_LAYERED
        | WS_EX_TRANSPARENT
        | WS_EX_NOREDIRECTIONBITMAP;
    let (x, y) = position(region, hide);
    let title = wide("dbb backdrop mirror");
    // SAFETY: the class and title strings are live for the call.
    unsafe {
        CreateWindowExW(
            ex,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            region.w as i32,
            region.h as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
    .map_err(win32("CreateWindowExW (mirror)"))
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
        let shared = Arc::new(TrackerShared::new(region));
        let mut own = ctx.own_windows.clone();
        own.push(ctx.glass_hwnd);
        own.push(hwnd);
        let thread_shared = shared.clone();
        let watcher = WinEventWatcher::start(move || {
            let mut tracker = ThumbTracker::new(hwnd, own, region, thread_shared);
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
    fn the_window_is_off_every_monitor_only_for_the_offscreen_variant() {
        let region = Region { x: 40, y: -10, w: 300, h: 60 };
        assert_eq!(position(region, HideMode::Cloak), (40, -10));
        assert_eq!(position(region, HideMode::Under), (40, -10));
        assert_eq!(position(region, HideMode::Offscreen), (OFFSCREEN, OFFSCREEN));
    }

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
