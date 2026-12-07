//! Measurements (ignored tests) for `docs/gpu-pass.md` item 4, the union cull: what a window hidden by two opaque windows
//! side by side costs while it is registered, and whether the cull changes a single pixel of the mirror.
//!
//! Own windows on the secondary monitor (`WS_EX_NOACTIVATE`, `SW_SHOWNOACTIVATE`, never activated, no input). A mirror-kind
//! window off every monitor shows the thumbnails [`behind`] lists; a capture session on it counts its frames and keeps the
//! newest one.
//!
//! * `two_windows_side_by_side_hide_the_one_below_them`: frameless popups overlapping by 20 px, the lower one repaints
//!   every 16 ms.
//! * `framed::framed_covers_hide_exactly_what_they_hide`: `WS_OVERLAPPEDWINDOW` windows (rounded corners, invisible
//!   resize border, translucent border ring, shadow) touching or overlapping, regions over the seam, at its corner,
//!   just below the corner squares and on a frame edge; the bytes of each region are compared with and without the cull.
//! * `drag::*`: what a drag costs the tracker (`stats.rebuilds`, `busy_ns`).
//!
//! `cargo test -p dbb-win --lib capture::spike::cull -- --ignored --nocapture --test-threads 1`
//!
//! Results: `docs/gpu-pass.md` section 7.3.

use std::{
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::{
            BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect,
            PAINTSTRUCT,
        },
        System::{Com::CoIncrementMTAUsage, LibraryLoader::GetModuleHandleW},
        UI::{
            HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
                GetWindowLongPtrW, PeekMessageW, RegisterClassExW, SetTimer, SetWindowLongPtrW,
                SetWindowPos, ShowWindow, TranslateMessage, GWLP_USERDATA, MSG, PM_REMOVE,
                SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WM_PAINT, WM_TIMER,
                WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, WS_POPUP,
                WS_VISIBLE,
            },
        },
    },
};

use super::{item_for_window, CaptureSession, D3d, SessionOptions};
use crate::backdrop::capture::{LocalRect, Reader};
use crate::{
    backdrop::{
        geometry::Region,
        mirror_window::create_hidden_window,
        thumbs::{Posing, ThumbSet},
        windows_set::{behind, Behind, Rules, WinEntry},
    },
    monitor::secondary_monitor,
};

mod drag;
mod framed;
mod hidden;

/// The animated windows' colour step, shared by every animated window.
static TICKS: AtomicU32 = AtomicU32::new(0);

/// Marks an animated window in its colour word (`GWLP_USERDATA`): the colour changes at every timer tick.
const ANIMATED: isize = 1 << 40;

/// Paints one solid colour (the window's `GWLP_USERDATA`); an animated window changes it at every tick.
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            TICKS.fetch_add(1, Ordering::SeqCst);
            // SAFETY: plain call on our own window.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: the paint cycle of our own window; the brush is deleted after use.
            unsafe {
                let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                let step = if data & ANIMATED != 0 {
                    TICKS.load(Ordering::SeqCst).wrapping_mul(0x0A0B0D)
                } else {
                    0
                };
                let colour = (data as u32 ^ step) & 0xFF_FFFF;
                let dc = BeginPaint(hwnd, &mut ps);
                let brush = CreateSolidBrush(COLORREF(colour));
                FillRect(dc, &ps.rcPaint, brush);
                let _ = DeleteObject(brush.into());
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        // SAFETY: the default handling of a message we did not take.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// A window of a scene: where, how big (the window rectangle), what it paints, whether it repaints every 16 ms, and
/// whether it is a `WS_OVERLAPPEDWINDOW` (rounded corners, an invisible resize border, a shadow) or a frameless popup.
#[derive(Clone, Copy)]
struct Spec {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    colour: u32,
    animated: bool,
    framed: bool,
}

/// Made on the calling thread, which must pump messages ([`pump`]).
fn window(s: Spec) -> HWND {
    // SAFETY: plain window creation on this thread.
    unsafe {
        let instance = GetModuleHandleW(None).expect("module");
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            lpszClassName: w!("dbb_cull_spike"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let style = if s.framed {
            WS_OVERLAPPEDWINDOW
        } else {
            WS_POPUP
        };
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("dbb_cull_spike"),
            PCWSTR::null(),
            style | WS_VISIBLE,
            s.x,
            s.y,
            s.w,
            s.h,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .expect("window");
        let data = s.colour as isize | if s.animated { ANIMATED } else { 0 };
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, data);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if s.animated {
            SetTimer(Some(hwnd), 1, 16, None);
        }
        hwnd
    }
}

/// The windows of this test are made per-monitor DPI aware, as dbb is: their DPI is the monitor's.
fn per_monitor_aware() {
    // SAFETY: a plain call that sets the awareness of this thread.
    let _ = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Lets this thread's windows handle their messages for `ms`.
fn pump(ms: u64) {
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_millis(ms) {
        let mut msg = MSG::default();
        // SAFETY: a message pump on the thread that owns the windows.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Moves window `h` to `(x, y)` without activating it.
fn move_to(h: HWND, x: i32, y: i32) {
    // SAFETY: our own window, moved on this thread.
    unsafe {
        SetWindowPos(
            h,
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .expect("moved");
}

/// What the mirror showed for one list.
struct Shown {
    registered: usize,
    frames_per_s: f64,
    pixels: Vec<u8>,
}

/// A mirror-kind window over `region` and a capture session on it.
struct Mirror {
    dest: HWND,
    frames: Arc<Mutex<u64>>,
    latest: Arc<Mutex<Vec<u8>>>,
    session: Option<CaptureSession>,
}

/// Keeps the process's multithreaded apartment alive for the rest of the run. Every test runs on its own thread, and the
/// `windows` crate caches the activation factory of `GraphicsCaptureSession` in a static: when the thread of the first test
/// ends, its implicit apartment goes with it and the cached factory is dead (an access violation in the next test's
/// `GraphicsCaptureSession::IsSupported`, found with a stack of the fault). The product's threads outlive their sessions.
fn keep_apartment() {
    static COOKIE: OnceLock<isize> = OnceLock::new();
    COOKIE.get_or_init(|| {
        // SAFETY: a plain call; the cookie is never given back, so the apartment stays.
        unsafe { CoIncrementMTAUsage() }.map_or(0, |c| c.0 as isize)
    });
}

impl Mirror {
    fn start(region: Region) -> Self {
        keep_apartment();
        let dest = create_hidden_window(region).expect("mirror window");
        pump(300);
        let frames = Arc::new(Mutex::new(0u64));
        let latest: Arc<Mutex<Vec<u8>>> = Arc::default();
        let (sink, pixels, reader) = (
            frames.clone(),
            latest.clone(),
            Mutex::new(Reader::default()),
        );
        let session = CaptureSession::start(
            D3d::new().expect("d3d"),
            item_for_window(dest.0 as isize).expect("item"),
            SessionOptions {
                min_update_100ns: Some(10_000),
                buffers: 4,
                every_frame: false,
                dirty_report: true,
            },
            move |d3d, frame| {
                *sink.lock().unwrap() += 1;
                let whole = LocalRect {
                    x: 0,
                    y: 0,
                    w: frame.size.0,
                    h: frame.size.1,
                };
                let read =
                    reader
                        .lock()
                        .unwrap()
                        .read(d3d, &frame.texture, frame.size, whole, Vec::new());
                if let Some(bgra) = read {
                    *pixels.lock().unwrap() = bgra;
                }
            },
        )
        .expect("session");
        Self {
            dest,
            frames,
            latest,
            session: Some(session),
        }
    }

    /// The list `behind` makes for this mirror with or without the cull.
    fn list(&self, region: Region, cull: bool, accept: &dyn Fn(isize) -> bool) -> Behind {
        let rules = Rules {
            animating: &|_| false,
            occlusion_cull: cull,
            shadows: true,
            include: Some(accept),
            skip_process: None,
        };
        behind(self.dest.0 as isize, region, &[], &rules)
    }

    /// Registers `entries`, lets the mirror settle, counts its frames for `secs` seconds and keeps the newest one.
    fn show(&self, entries: &[WinEntry], region: Region, secs: u64) -> Shown {
        let mut set = ThumbSet::new(self.dest.0 as isize, region, true);
        set.apply(entries, &Posing::none());
        pump(500);
        *self.frames.lock().unwrap() = 0;
        pump(secs * 1000);
        let frames = *self.frames.lock().unwrap();
        let shown = Shown {
            registered: set.len(),
            frames_per_s: frames as f64 / secs as f64,
            pixels: self.latest.lock().unwrap().clone(),
        };
        drop(set);
        pump(200);
        shown
    }
}

impl Drop for Mirror {
    fn drop(&mut self) {
        drop(self.session.take());
        // SAFETY: our own window, destroyed on the thread that made it.
        unsafe {
            let _ = DestroyWindow(self.dest);
        }
    }
}

/// The pixels (x, y) of a BGRA frame `width` pixels wide where `a` and `b` differ: the first few, to see where.
fn differing_pixels(a: &[u8], b: &[u8], width: u32) -> Vec<(u32, u32)> {
    let mut found: Vec<(u32, u32)> = a
        .chunks(4)
        .zip(b.chunks(4))
        .enumerate()
        .filter(|(_, (p, q))| p != q)
        .map(|(i, _)| (i as u32 % width, i as u32 / width))
        .collect();
    found.dedup_by_key(|p| p.0);
    found.truncate(12);
    found
}

/// How many bytes of two frames of the same size differ.
fn differing(a: &[u8], b: &[u8]) -> usize {
    assert!(!a.is_empty() && a.len() == b.len(), "no frame to compare");
    a.iter().zip(b).filter(|(p, q)| p != q).count()
}

/// `A` repaints every 16 ms under `B` and `C`, frameless and opaque, side by side and overlapping by 20 px (the cull counts
/// every non-maximised window as having a translucent border, so frames that only touch would not hide `A`), together
/// (not alone) covering the region.
#[test]
#[ignore = "opens windows on the secondary monitor and captures a mirror; run by hand"]
fn two_windows_side_by_side_hide_the_one_below_them() {
    per_monitor_aware();
    let Some(mon) = secondary_monitor() else {
        println!("[cull] no secondary monitor: nothing measured");
        return;
    };
    let popup = |x, y, w, h, colour, animated| {
        window(Spec {
            x: mon.x + x,
            y: mon.y + y,
            w,
            h,
            colour,
            animated,
            framed: false,
        })
    };
    let a = popup(50, 150, 700, 400, 0x30_8040, true);
    let b = popup(100, 200, 300, 300, 0x20_20C0, false);
    let c = popup(380, 200, 300, 300, 0xC0_4020, false);
    let region = Region {
        x: mon.x + 300,
        y: mon.y + 300,
        w: 200,
        h: 100,
    };
    let mirror = Mirror::start(region);
    let ours = [a.0 as isize, b.0 as isize, c.0 as isize];
    let accept = move |h: isize| ours.contains(&h);
    let name = |h: isize| {
        ["A (animated, below)", "B (still)", "C (still)"]
            [ours.iter().position(|&o| o == h).unwrap_or(0)]
    };
    let mut shown = Vec::new();
    for (what, cull) in [
        ("without the union cull", false),
        ("with the union cull", true),
    ] {
        let found = mirror.list(region, cull, &accept);
        let list: Vec<&str> = found
            .entries
            .iter()
            .filter(|e| !e.culled)
            .map(|e| name(e.hwnd))
            .collect();
        let s = mirror.show(&found.entries, region, 4);
        println!(
            "[cull] {what:<24}: registered {}, shown {list:?}, {:.1} mirror frames/s while A repaints under B and C",
            s.registered, s.frames_per_s
        );
        shown.push(s);
    }
    let bytes = differing(&shown[0].pixels, &shown[1].pixels);
    println!(
        "[cull] mirror pixels over the region ({} bytes): {bytes} bytes differ between the two lists",
        shown[0].pixels.len()
    );
    assert_eq!(bytes, 0, "a hidden window shows nothing");
    // SAFETY: our own windows, destroyed on the thread that made them.
    unsafe {
        for h in [a, b, c] {
            let _ = DestroyWindow(h);
        }
    }
}
