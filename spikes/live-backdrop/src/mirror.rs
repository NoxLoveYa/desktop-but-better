//! LB1: the mirror source. A window of ours sits directly under the glass, covers the region
//! (glass + draw margin + blur reach), is filled by DWM (M1: the host backdrop brush,
//! `mirror_backdrop.rs`) and is captured alone with `CreateForWindow` (`wgc.rs`). The glass
//! is above the mirror, so it is never in the mirror's pixels: no feedback, no affinity.
//!
//! This file owns the window: its styles, its place in the z-order and the hide variants
//! (`--hide`):
//!
//! * `cloak`: `DWMWA_CLOAK` (still composed by DWM, not shown);
//! * `under`: uncloaked right under the glass, click-through;
//! * `offscreen`: moved off every monitor;
//! * `alpha`: a layered window at 1/255 opacity.
//!
//! Which of them still gives the capture a host backdrop is the LB1 question: the source
//! logs what the first frames contain, the content gate (`--test content`) judges it.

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
            WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
            WS_POPUP,
        },
    },
};

use crate::{
    layout::Region,
    mirror_backdrop::HostBackdrop,
    source::{BackdropFrame, BackdropSource, HideMode, SourceContext, SourceCounters},
    sys::{
        affinity::Registry,
        win::{hwnd_from_value, set_cloak},
    },
    wgc::WindowFeed,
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
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The mirror window, created on the calling (UI) thread.
fn create_window(region: Region, hide: HideMode) -> Result<HWND, String> {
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
    let ex = WS_EX_TOPMOST
        | WS_EX_TOOLWINDOW
        | WS_EX_NOACTIVATE
        | WS_EX_NOREDIRECTIONBITMAP
        | WS_EX_LAYERED
        | WS_EX_TRANSPARENT;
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

/// The LB1 source: mirror window + host backdrop + window capture.
pub struct MirrorSource {
    hide: HideMode,
    hwnd: Option<HWND>,
    glass: isize,
    region: Region,
    backdrop: Option<HostBackdrop>,
    feed: Option<WindowFeed>,
    registry: Option<Registry>,
    counters: Arc<SourceCounters>,
}

impl MirrorSource {
    pub fn host_backdrop() -> Self {
        Self {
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
            feed: None,
            registry: None,
            counters: Arc::new(SourceCounters::default()),
        }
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
}

impl BackdropSource for MirrorSource {
    fn name(&self) -> &'static str {
        "mirror-backdrop"
    }

    fn start(&mut self, ctx: &SourceContext, region: Region) -> Result<(), String> {
        self.hide = ctx.hide;
        self.glass = ctx.glass_hwnd;
        self.region = region;
        let hwnd = create_window(region, ctx.hide)?;
        self.hwnd = Some(hwnd);
        self.registry = Some(ctx.registry.clone());
        ctx.registry.register("mirror", hwnd.0 as isize);
        ctx.registry.check("start (mirror)");

        // Show it below the glass (which is still hidden), host backdrop attached.
        self.stack_under_glass();
        self.backdrop = Some(HostBackdrop::attach(
            hwnd.0 as isize,
            (region.w, region.h),
            ctx.poke,
        )?);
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
        println!("{} (hide {:?})", self.describe(), ctx.hide);
        crate::sys::win::dwm_flush();

        self.feed = Some(WindowFeed::start(
            hwnd.0 as isize,
            region,
            ctx.monitor,
            ctx.wake.clone(),
            self.counters.clone(),
            ctx.out.clone(),
        )?);
        Ok(())
    }

    fn region(&self) -> Region {
        self.region
    }

    fn set_region(&mut self, region: Region) {
        // Not exercised by the harness (the glass does not move): the mirror follows by
        // moving and resizing, the sprite follows the size, and a new session is made at
        // the new size.
        if region == self.region {
            return;
        }
        self.region = region;
        let (Some(hwnd), Some(backdrop)) = (self.hwnd, self.backdrop.as_ref()) else {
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
        backdrop.resize((region.w, region.h));
    }

    fn take(&mut self) -> Option<BackdropFrame> {
        self.feed.as_mut()?.take()
    }

    fn recycle(&mut self, bgra: Vec<u8>) {
        if let Some(feed) = self.feed.as_mut() {
            feed.recycle(bgra);
        }
    }

    fn counters(&self) -> Arc<SourceCounters> {
        self.counters.clone()
    }

    fn glass_raised(&mut self) {
        self.stack_under_glass();
        println!("mirror stacked under the glass: {}", self.describe());
    }

    fn stop(&mut self) {
        if let Some(feed) = self.feed.as_mut() {
            feed.stop();
            let s = feed.stats();
            println!(
                "mirror capture: {} OS frames, {} published, {} unsettled (alpha < 250, dropped), {} clean (no dirty rect, not read), {} size mismatches; settled after {:?} ms; dirty verify: {} missed changes, {} false alarms",
                s.os_frames, s.published, s.unsettled, s.clean, s.size_mismatch, s.settle_ms, s.dirty_misses, s.dirty_false_alarms
            );
        }
        self.feed = None;
        self.backdrop = None;
        if let Some(hwnd) = self.hwnd.take() {
            if let Some(registry) = &self.registry {
                registry.unregister(hwnd.0 as isize);
            }
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }
}
