//! The mirror source (LB1 and LB2). A window of ours sits directly under the glass, covers the
//! region (glass + draw margin + blur reach), is filled by DWM and is captured alone with
//! `CreateForWindow` (`wgc.rs`). The glass is above the mirror, so it is never in the mirror's
//! pixels: no feedback, no affinity.
//!
//! What fills the mirror is the only difference between the two sources:
//!
//! * `mirror-backdrop` (LB1, M1): a Windows.UI.Composition sprite painted with the host
//!   backdrop brush (`mirror_backdrop.rs`): a negative result, see the README;
//! * `mirror-thumbs` (LB2, M2): one DWM thumbnail per window behind the region, kept in z-order
//!   by WinEvents (`mirror_thumbs.rs`, `windows_set.rs`).
//!
//! This file owns the window: its styles, its place in the z-order and the hide variants
//! (`--hide`):
//!
//! * `cloak`: `DWMWA_CLOAK` (still composed by DWM, not shown);
//! * `under`: uncloaked right under the glass, click-through;
//! * `offscreen`: moved off every monitor;
//! * `alpha`: a layered window at 1/255 opacity.

use std::sync::Arc;

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect, LoadCursorW,
            RegisterClassExW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, IDC_ARROW,
            LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE, WM_ERASEBKGND,
            WM_MOUSEACTIVATE, WM_NCHITTEST, WM_SETTINGCHANGE, WNDCLASSEXW, WS_EX_LAYERED,
            WS_EX_NOACTIVATE,
            WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
            WS_POPUP, WINDOW_EX_STYLE,
        },
    },
};

use crate::{
    anim_settings,
    layout::Region,
    mirror_backdrop::HostBackdrop,
    mirror_thumbs,
    share::GpuHandles,
    source::{BackdropFrame, BackdropSource, HideMode, SourceContext, SourceCounters, Wake},
    sys::{
        affinity::Registry,
        cpu::Calibration,
        win::{hwnd_from_value, set_cloak, MonitorInfo},
    },
    thumb_tracker::{
        AnimConfig, ThumbTracker, TrackerShared, CMD_PAUSE, CMD_REBUILD, CMD_REGION, CMD_RESUME,
    },
    wgc::{FeedOptions, WindowFeed},
    windows_set::{self, WinEventWatcher},
};

/// `HTTRANSPARENT`: the hit test passes to the window below.
const HTTRANSPARENT: isize = -1;
/// `MA_NOACTIVATE`: a click does not activate the window.
const MA_NOACTIVATE: isize = 3;

/// Where "off every monitor" is.
const OFFSCREEN: i32 = -30_000;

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
        // The mirror never takes input: the host backdrop "hit-tests as opaque", so the
        // window itself must hand every click to what is below.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
        WM_ERASEBKGND => LRESULT(1),
        // The animation settings are read again when the person changes one (LB2b-3); the broadcast
        // reaches every top-level window, hidden and cloaked ones included.
        WM_SETTINGCHANGE => {
            anim_settings::on_setting_change(wparam.0);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The mirror window, created on the calling (UI) thread. `redirect` keeps the window's
/// redirection bitmap (the thumbnail mirror may need one: `LB_MIRROR_REDIRECT=1`).
fn create_window(region: Region, hide: HideMode, redirect: bool) -> Result<HWND, String> {
    let instance =
        unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandleW: {e}"))?;
    let class_name = wide("live-backdrop-mirror");
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    // Registering twice fails with "class exists": harmless.
    unsafe { RegisterClassExW(&class) };
    // Layered + transparent: the system hit test skips the window altogether, also for
    // windows of other threads (`HTTRANSPARENT` from the window proc only reaches windows of
    // the same thread; the click-through check of LB1 measured that).
    let mut ex: WINDOW_EX_STYLE =
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
    if !redirect {
        ex |= WS_EX_NOREDIRECTIONBITMAP;
    }
    let (x, y) = if hide == HideMode::Offscreen {
        (OFFSCREEN, OFFSCREEN)
    } else {
        (region.x, region.y)
    };
    let title = wide("live-backdrop mirror");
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
    .map_err(|e| format!("CreateWindowExW (mirror): {e}"))
}

/// A window the size of `region`, off every monitor, layered and click-through, shown: a
/// destination for tests that put a thumbnail of something into it and capture it.
pub fn create_hidden_window(region: Region) -> Result<HWND, String> {
    let hwnd = create_window(region, HideMode::Offscreen, false)?;
    unsafe { SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA) }
        .map_err(|e| format!("SetLayeredWindowAttributes: {e}"))?;
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    Ok(hwnd)
}

/// What fills the mirror window.
enum Fill {
    Host,
    Thumbs,
}

/// The thumbnail mirror's tracker thread and what it shares.
struct Tracking {
    watcher: WinEventWatcher,
    shared: Arc<TrackerShared>,
}

/// What a capture session needs again when it is restarted after option B.
struct FeedConfig {
    monitor: MonitorInfo,
    wake: Wake,
    out: std::path::PathBuf,
    gpu: Option<GpuHandles>,
}

/// The mirror source: mirror window + (host backdrop | thumbnails) + window capture.
pub struct MirrorSource {
    fill: Fill,
    hide: HideMode,
    hwnd: Option<HWND>,
    glass: isize,
    region: Region,
    backdrop: Option<HostBackdrop>,
    tracking: Option<Tracking>,
    feed: Option<WindowFeed>,
    feed_config: Option<FeedConfig>,
    registry: Option<Registry>,
    counters: Arc<SourceCounters>,
    /// `CMD_PAUSE` / `CMD_RESUME` commands sent to the tracker so far.
    tracker_commands: u64,
}

impl MirrorSource {
    fn new(fill: Fill) -> Self {
        Self {
            fill,
            hide: HideMode::Cloak,
            hwnd: None,
            glass: 0,
            region: Region {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
            backdrop: None,
            tracking: None,
            feed: None,
            feed_config: None,
            registry: None,
            counters: Arc::new(SourceCounters::default()),
            tracker_commands: 0,
        }
    }

    fn feed_options(&self, quiet: bool) -> FeedOptions {
        FeedOptions {
            require_opaque: matches!(self.fill, Fill::Host),
            min_update_us: matches!(self.fill, Fill::Thumbs).then_some(1000),
            // The host backdrop mirror (LB1) stays on the CPU path: it is a negative result and
            // LB4 is for the thumbnail mirror.
            gpu: self
                .feed_config
                .as_ref()
                .and_then(|c| c.gpu.clone())
                .filter(|_| matches!(self.fill, Fill::Thumbs)),
            quiet,
        }
    }

    /// Starts a capture session on the mirror window.
    fn start_feed(&mut self, quiet: bool) -> Result<(), String> {
        let (Some(hwnd), Some(cfg)) = (self.hwnd, self.feed_config.as_ref()) else {
            return Err("the mirror window is not made yet".into());
        };
        let feed = WindowFeed::start(
            hwnd.0 as isize,
            self.region,
            cfg.monitor,
            cfg.wake.clone(),
            self.counters.clone(),
            cfg.out.clone(),
            self.feed_options(quiet),
        )?;
        self.feed = Some(feed);
        Ok(())
    }

    /// Stops the capture session and prints what it counted.
    fn stop_feed(&mut self) {
        let Some(mut feed) = self.feed.take() else {
            return;
        };
        feed.stop();
        let s = feed.stats();
        println!(
            "mirror capture: {} OS frames, {} published, {} unsettled (alpha < 250, dropped), {} clean (no dirty rect, not read), {} size mismatches; settled after {:?} ms; dirty verify: {} missed changes, {} false alarms",
            s.os_frames, s.published, s.unsettled, s.clean, s.size_mismatch, s.settle_ms, s.dirty_misses, s.dirty_false_alarms
        );
        if s.handled > 0 {
            let cal = Calibration::cached();
            let ms = |cycles: u64| cal.map_or(f64::NAN, |c| c.ms(cycles));
            println!(
                "capture handler (pool thread, {} path): {} frames handled, {:.3} ms CPU per frame on average, {:.3} ms at most",
                if feed.ring().is_some() { "GPU" } else { "CPU readback" },
                s.handled,
                ms(s.handler_cycles) / s.handled as f64,
                ms(s.handler_max_cycles),
            );
        }
        if s.gpu_verified > 0 {
            println!(
                "GPU copies vs the CPU reference (LB_VERIFY_GPU): {} frames compared, {} differed",
                s.gpu_verified, s.gpu_mismatched
            );
        }
        if let Some(ring) = feed.ring() {
            use std::sync::atomic::Ordering::Relaxed;
            println!(
                "GPU ring: {} frames written, {} unread frames replaced by a newer one, {} dropped (no free slot), {} failed (fence call)",
                ring.stats.written.load(Relaxed),
                ring.stats.replaced.load(Relaxed),
                ring.stats.dropped.load(Relaxed),
                ring.stats.failed.load(Relaxed),
            );
        }
    }

    /// LB1: the host backdrop mirror.
    pub fn host_backdrop() -> Self {
        Self::new(Fill::Host)
    }

    /// LB2: the thumbnail mirror.
    pub fn thumbnails() -> Self {
        Self::new(Fill::Thumbs)
    }

    /// Stacks the mirror directly below the glass without moving or activating either.
    fn stack_under_glass(&self) {
        let Some(hwnd) = self.hwnd else {
            return;
        };
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(hwnd_from_value(self.glass)),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
    }

    /// Where the window actually is, for the log.
    fn describe(&self) -> String {
        let Some(hwnd) = self.hwnd else {
            return "no window".into();
        };
        let mut r = windows::Win32::Foundation::RECT::default();
        let _ = unsafe { GetWindowRect(hwnd, &mut r) };
        format!(
            "mirror hwnd 0x{:X} at ({}, {}) {}x{}",
            hwnd.0 as isize,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top
        )
    }

    /// Thumbnail mirror: the tracker thread (WinEvent hooks and the thumbnails).
    fn start_tracking(&mut self, ctx: &SourceContext, hwnd: isize, region: Region) -> Result<(), String> {
        let shared = Arc::new(TrackerShared::new(region));
        *self.counters.tracker.lock().unwrap_or_else(|p| p.into_inner()) = Some(shared.clone());
        let mut own = ctx.own_windows.clone();
        own.push(ctx.glass_hwnd);
        own.push(hwnd);
        let thread_shared = shared.clone();
        let config = AnimConfig::new(ctx.anim_fps_cap, ctx.monitor.refresh_hz);
        let watcher = WinEventWatcher::start(move || {
            let mut tracker = ThumbTracker::new(hwnd, own, region, thread_shared, config);
            Ok(move |event| tracker.handle(event))
        })?;
        println!(
            "window animations: {} (settings: {}), ticks at most {} per second, lead {} frame(s)",
            if anim_settings::enabled() { "played" } else { "off" },
            crate::sys::win::AnimationSettings::read().describe(),
            if config.fps_cap == 0 { "one per compositor frame".to_string() } else { config.fps_cap.to_string() },
            config.lead_frames
        );
        let list = shared
            .last_list
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        println!("thumbnail mirror: {} windows behind the region (bottom to top):", list.len());
        for line in windows_set::describe(&list) {
            println!("    {line}");
        }
        println!("desktop windows:");
        for line in mirror_thumbs::desktop_tree() {
            println!("    {line}");
        }
        self.tracking = Some(Tracking { watcher, shared });
        Ok(())
    }
}

impl BackdropSource for MirrorSource {
    fn name(&self) -> &'static str {
        match self.fill {
            Fill::Host => "mirror-backdrop",
            Fill::Thumbs => "mirror-thumbs",
        }
    }

    fn start(&mut self, ctx: &SourceContext, region: Region) -> Result<(), String> {
        self.hide = ctx.hide;
        self.glass = ctx.glass_hwnd;
        self.region = region;
        let redirect = std::env::var_os("LB_MIRROR_REDIRECT").is_some();
        let hwnd = create_window(region, ctx.hide, redirect)?;
        self.hwnd = Some(hwnd);
        self.registry = Some(ctx.registry.clone());
        ctx.registry.register("mirror", hwnd.0 as isize);
        ctx.registry.check("start (mirror)");

        // Show it below the glass (which is still hidden), fill attached.
        self.stack_under_glass();
        if matches!(self.fill, Fill::Host) {
            self.backdrop = Some(HostBackdrop::attach(
                hwnd.0 as isize,
                (region.w, region.h),
                ctx.poke,
            )?);
        }
        // The layered attribute makes the window drawn at all: full opacity, or 1/255 for
        // the `alpha` hide variant.
        let opacity = if ctx.hide == HideMode::Alpha { 1 } else { 255 };
        unsafe { SetLayeredWindowAttributes(hwnd, Default::default(), opacity, LWA_ALPHA) }
            .map_err(|e| format!("SetLayeredWindowAttributes: {e}"))?;
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        self.stack_under_glass();
        if ctx.hide == HideMode::Cloak {
            set_cloak(hwnd, true)?;
        }
        println!(
            "{} (hide {:?}, redirection bitmap {redirect})",
            self.describe(),
            ctx.hide
        );
        crate::sys::win::dwm_flush();
        if matches!(self.fill, Fill::Thumbs) {
            self.start_tracking(ctx, hwnd.0 as isize, region)?;
            crate::sys::win::dwm_flush();
        }

        self.feed_config = Some(FeedConfig {
            monitor: ctx.monitor,
            wake: ctx.wake.clone(),
            out: ctx.out.clone(),
            gpu: ctx.gpu.clone(),
        });
        self.start_feed(false)
    }

    fn region(&self) -> Region {
        self.region
    }

    fn set_region(&mut self, region: Region) {
        // Not exercised by the harness (the glass does not move): the mirror follows by
        // moving and resizing, the sprite or the thumbnails follow the size, and a new
        // session is made at the new size.
        if region == self.region {
            return;
        }
        self.region = region;
        let Some(hwnd) = self.hwnd else {
            return;
        };
        let (x, y) = if self.hide == HideMode::Offscreen {
            (OFFSCREEN, OFFSCREEN)
        } else {
            (region.x, region.y)
        };
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(hwnd_from_value(self.glass)),
                x,
                y,
                region.w as i32,
                region.h as i32,
                SWP_NOACTIVATE,
            )
        };
        if let Some(backdrop) = self.backdrop.as_ref() {
            backdrop.resize((region.w, region.h));
        }
        if let Some(t) = self.tracking.as_ref() {
            *t.shared.region.lock().unwrap_or_else(|p| p.into_inner()) = region;
            t.watcher.post(CMD_REGION);
        }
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
        if let Some(t) = self.tracking.as_ref() {
            t.watcher.post(CMD_PAUSE);
            self.tracker_commands += 1;
            if !t.shared.wait_ack(self.tracker_commands, std::time::Duration::from_millis(500)) {
                println!("thumbnail tracker did not acknowledge the pause within 500 ms");
            }
        }
    }

    fn resume(&mut self) -> Result<(), String> {
        if self.feed.is_some() {
            return Ok(());
        }
        if let Some(t) = self.tracking.as_ref() {
            t.watcher.post(CMD_RESUME);
            self.tracker_commands += 1;
            if !t.shared.wait_ack(self.tracker_commands, std::time::Duration::from_millis(500)) {
                println!("thumbnail tracker did not acknowledge the resume within 500 ms");
            }
            // The thumbnails reach the mirror at the next DWM frame: a session that starts
            // before that would deliver an empty first frame.
            crate::sys::win::dwm_flush();
        }
        self.start_feed(true)
    }

    fn counters(&self) -> Arc<SourceCounters> {
        self.counters.clone()
    }

    fn glass_raised(&mut self) {
        self.stack_under_glass();
        if let Some(t) = self.tracking.as_ref() {
            // Which windows are below the mirror may have changed.
            t.watcher.post(CMD_REBUILD);
        }
        println!("mirror stacked under the glass: {}", self.describe());
    }

    fn stop(&mut self) {
        self.stop_feed();
        self.backdrop = None;
        if let Some(mut t) = self.tracking.take() {
            use std::sync::atomic::Ordering::Relaxed;
            t.watcher.stop();
            let s = &t.shared.stats;
            println!(
                "thumbnail tracker: {} rebuilds ({} thumbnails registered), {} moves applied, {} moves ignored, {} ms in the handler; WinEvent callbacks {} of which {} for top-level windows",
                s.rebuilds.load(Relaxed),
                s.registered.load(Relaxed),
                s.moves.load(Relaxed),
                s.ignored_moves.load(Relaxed),
                s.busy_ns.load(Relaxed) / 1_000_000,
                t.watcher.stats.callbacks.load(Relaxed),
                t.watcher.stats.delivered.load(Relaxed),
            );
            println!(
                "window animations: {} opens, {} hides, {} closes played; {} ticks handled in {} ms; {} thumbnails registered at the end",
                s.opens.load(Relaxed),
                s.hides.load(Relaxed),
                s.closes.load(Relaxed),
                s.ticks.load(Relaxed),
                s.tick_ns.load(Relaxed) / 1_000_000,
                s.thumbs.load(Relaxed),
            );
        }
        if let Some(hwnd) = self.hwnd.take() {
            if let Some(registry) = &self.registry {
                registry.unregister(hwnd.0 as isize);
            }
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }
}
