//! The Win32 side of [`super`]: the window tree of the desktop layer and the thumbnail capture.

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use windows::{
    core::BOOL,
    Win32::{
        Foundation::{HWND, LPARAM, RECT},
        Graphics::Dwm::{
            DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
            DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
            DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE, DWM_TNP_VISIBLE,
        },
        System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED},
        UI::WindowsAndMessaging::{
            DestroyWindow, DispatchMessageW, EnumChildWindows, EnumWindows, GetClassNameW,
            GetParent, GetShellWindow, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
            PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
        },
    },
};

use super::{covers, detect, source_rect, Captured, Layer, Node};
use crate::backdrop::{
    capture::{item_for_window, CaptureSession, D3d, LocalRect, Reader, SessionOptions},
    mirror_window::create_hidden_window,
    Rect, Region,
};

/// How long a capture waits for DWM to compose the thumbnail into the mirror window.
const FRAME_TIMEOUT: Duration = Duration::from_millis(1500);

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: `buf` is a live local; the call writes at most its length.
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn node_of(h: HWND) -> Node {
    let mut pid = 0u32;
    // SAFETY: plain calls on a window handle; a stale handle makes them fail and the defaults stay.
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        Node {
            hwnd: h.0 as isize,
            parent: GetParent(h).map_or(0, |p| p.0 as isize),
            class: class_of(h),
            pid,
            visible: IsWindowVisible(h).as_bool(),
        }
    }
}

unsafe extern "system" fn on_top(h: HWND, l: LPARAM) -> BOOL {
    // SAFETY: `l` is the `Vec<Node>` `snapshot` passed, alive for the whole enumeration.
    let nodes = unsafe { &mut *(l.0 as *mut Vec<Node>) };
    let class = class_of(h);
    if class == "Progman" || class == "WorkerW" {
        nodes.push(node_of(h));
        // SAFETY: as above, for the child enumeration.
        let _ = unsafe { EnumChildWindows(Some(h), Some(on_child), l) };
    }
    true.into()
}

unsafe extern "system" fn on_child(h: HWND, l: LPARAM) -> BOOL {
    // SAFETY: as in `on_top`.
    let nodes = unsafe { &mut *(l.0 as *mut Vec<Node>) };
    nodes.push(node_of(h));
    true.into()
}

/// Every top-level `Progman` and `WorkerW` with all their descendants (see [`Node`]).
pub fn snapshot() -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    // SAFETY: the pointer outlives the call; the callbacks only run inside it.
    let _ = unsafe { EnumWindows(Some(on_top), LPARAM(&mut nodes as *mut Vec<Node> as isize)) };
    nodes
}

/// The desktop layer of this session now.
pub fn detect_now() -> Option<Layer> {
    // SAFETY: a plain call.
    let shell = unsafe { GetShellWindow() }.0 as isize;
    detect(&snapshot(), shell)
}

fn rect_of(h: isize) -> Option<Rect> {
    let mut r = RECT::default();
    // SAFETY: `r` is a live local; a stale handle makes the call fail.
    unsafe { GetWindowRect(HWND(h as *mut _), &mut r) }.ok()?;
    Some(Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    })
}

thread_local! {
    static RO_DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `RoInitialize` once for this thread, never undone: the thread's apartment ends with the thread. (Uninitialising
/// after each capture left activation factories the WinRT bindings had cached pointing into the ended apartment: the
/// next capture on the same thread crashed.) A thread that is already in another apartment answers with an error and
/// keeps it.
fn init_winrt() {
    if !RO_DONE.replace(true) {
        // SAFETY: a plain call.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    }
}

/// The hidden mirror window and the thumbnail in it; both go when this is dropped.
struct Mirror {
    window: HWND,
    thumb: Option<isize>,
}

impl Drop for Mirror {
    fn drop(&mut self) {
        if let Some(t) = self.thumb.take() {
            // SAFETY: registered by `show`, unregistered once.
            let _ = unsafe { DwmUnregisterThumbnail(t) };
        }
        // SAFETY: the window was made on this thread.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

impl Mirror {
    /// Shows `source_rect` of `source` over the whole mirror window (`size` px).
    fn show(&mut self, source: isize, source_rect: Rect, size: [u32; 2]) -> Result<(), String> {
        // SAFETY: plain call with two window handles.
        let thumb = unsafe { DwmRegisterThumbnail(self.window, HWND(source as *mut _)) }
            .map_err(|e| format!("DwmRegisterThumbnail: {e}"))?;
        self.thumb = Some(thumb);
        // SAFETY: `thumb` was just registered.
        let src = unsafe { DwmQueryThumbnailSourceSize(thumb) }
            .map_err(|e| format!("DwmQueryThumbnailSourceSize: {e}"))?;
        if src.cx <= 0 || src.cy <= 0 {
            return Err("the window has no surface".into());
        }
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_RECTSOURCE
                | DWM_TNP_OPACITY
                | DWM_TNP_VISIBLE,
            rcDestination: RECT {
                left: 0,
                top: 0,
                right: size[0] as i32,
                bottom: size[1] as i32,
            },
            rcSource: RECT {
                left: source_rect.left,
                top: source_rect.top,
                right: source_rect.right,
                bottom: source_rect.bottom,
            },
            opacity: 255,
            fVisible: true.into(),
            fSourceClientAreaOnly: false.into(),
        };
        // SAFETY: a live thumbnail and a valid description.
        unsafe { DwmUpdateThumbnailProperties(thumb, &props) }
            .map_err(|e| format!("DwmUpdateThumbnailProperties: {e}"))
    }
}

fn pump_messages() {
    let mut msg = MSG::default();
    // SAFETY: plain message dispatch for the window of this thread.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Captures `region` (`[x0, y0, x1, y1]` in pixels of `monitor`) of `layer`, scaled to `out` px, as straight opaque
/// RGBA8. Tries [`Layer::candidates`] in order: a window DWM refuses or that does not cover the area falls through to
/// the next. Blocks until DWM has composed the frame (tens to a few hundred ms) and keeps no window, session or
/// thumbnail afterwards. Use it from a worker thread: it creates a hidden window and pumps that window's messages.
/// The process needs per-monitor DPI awareness ([`crate::dpi::make_dpi_aware`]) for the pixel maths to hold.
pub fn capture_region(
    layer: Layer,
    monitor: Rect,
    region: [f32; 4],
    out: [u32; 2],
) -> Result<Captured, String> {
    let (ow, oh) = (out[0].clamp(1, 4096), out[1].clamp(1, 4096));
    init_winrt();
    let mut tried: Vec<String> = Vec::new();
    for source in layer.candidates() {
        let Some(window) = rect_of(source) else {
            tried.push(format!("window {source:#x} is gone"));
            continue;
        };
        if !covers(window, monitor, region) {
            tried.push(format!(
                "window {source:#x} ({window:?}) does not cover the area"
            ));
            continue;
        }
        match capture_one(source, source_rect(window, monitor, region), [ow, oh]) {
            Ok(rgba) => {
                return Ok(Captured {
                    rgba,
                    size: [ow, oh],
                    layer,
                    source,
                    tried,
                })
            }
            Err(e) => tried.push(format!("window {source:#x}: {e}")),
        }
    }
    Err(if tried.is_empty() {
        "no window to capture".into()
    } else {
        tried.join("; ")
    })
}

fn capture_one(source: isize, rect: Rect, size: [u32; 2]) -> Result<Vec<u8>, String> {
    let window = create_hidden_window(Region {
        x: 0,
        y: 0,
        w: size[0],
        h: size[1],
    })
    .map_err(|e| e.to_string())?;
    let mut mirror = Mirror {
        window,
        thumb: None,
    };
    mirror.show(source, rect, size)?;
    let d3d = D3d::new().map_err(|e| e.to_string())?;
    let item = item_for_window(window.0 as isize).map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let mut reader = Reader::default();
    let _session = CaptureSession::start(
        d3d,
        item,
        SessionOptions {
            min_update_100ns: None,
            buffers: 2,
            every_frame: false,
            dirty_report: false,
        },
        move |d3d, frame| {
            let r = LocalRect {
                x: 0,
                y: 0,
                w: size[0],
                h: size[1],
            };
            if let Some(bgra) = reader.read(d3d, &frame.texture, frame.size, r, Vec::new()) {
                let _ = tx.send(bgra);
            }
        },
    )
    .map_err(|e| e.to_string())?;
    let end = Instant::now() + FRAME_TIMEOUT;
    loop {
        pump_messages();
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("DWM composed no frame of the thumbnail in time".into());
        }
        match rx.recv_timeout(left.min(Duration::from_millis(15))) {
            Ok(mut bgra) => {
                // A frame made before the thumbnail was composed is fully transparent: wait for the next.
                if bgra.as_chunks::<4>().0.iter().any(|p| p[3] != 0) {
                    to_opaque_rgba(&mut bgra);
                    return Ok(bgra);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("the capture ended".into()),
        }
    }
}

/// BGRA (the capture's format) to opaque straight RGBA, in place.
fn to_opaque_rgba(px: &mut [u8]) {
    for p in px.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        p[3] = 255;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_becomes_opaque_rgba() {
        let mut px = [10, 20, 30, 0, 1, 2, 3, 255];
        to_opaque_rgba(&mut px);
        assert_eq!(px, [30, 20, 10, 255, 3, 2, 1, 255]);
    }

    /// The real layer on this PC: detection never panics and finds a `Progman` on a normal desktop.
    #[test]
    fn the_real_desktop_has_a_layer() {
        if let Some(l) = detect_now() {
            assert!(l.window != 0 && l.progman != 0);
        }
    }
}
