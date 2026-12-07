//! Measurement (ignored test) for `docs/gpu-pass.md` item 4: what a window hidden by two opaque windows side by side costs
//! while it is registered, and the list [`behind`] makes with and without the cull.
//!
//! Own windows on the secondary monitor (`WS_EX_NOACTIVATE`, `SW_SHOWNOACTIVATE`, never activated, no input): `A` repaints
//! every 16 ms, `B` and `C` are still and opaque, side by side, and together (not alone) cover the region over `A`. A
//! mirror-kind window off every monitor shows the thumbnails [`behind`] lists; a capture session on it counts its frames.
//!
//! `cargo test -p dbb-win --lib capture::spike::cull -- --ignored --nocapture`
//!
//! Result (2026-12-07, 2560x1440 secondary monitor, `A` 700x400 repainting every 16 ms under `B` and `C`, 300x300 each):
//! without the union cull 3 thumbnails registered and the mirror delivered 40 frames/s; with it 2 (`B`, `C`) and
//! 0 frames/s; 0 of the 80000 bytes of the region differ between the two.

use std::{
    sync::{Arc, Mutex},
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
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, SetTimer, ShowWindow,
            SW_SHOWNOACTIVATE, WM_PAINT, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_POPUP, WS_VISIBLE,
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
        windows_set::{behind, Rules},
    },
    monitor::secondary_monitor,
};

/// Paints one solid colour; with a timer it changes colour at every tick.
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    static TICKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    match msg {
        WM_TIMER => {
            TICKS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            // SAFETY: plain call on our own window.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let tick = TICKS.load(std::sync::atomic::Ordering::SeqCst);
            // SAFETY: the paint cycle of our own window; the brush is deleted after use.
            unsafe {
                let dc = BeginPaint(hwnd, &mut ps);
                let brush = CreateSolidBrush(COLORREF(tick.wrapping_mul(0x0A0B0D) & 0xFFFFFF));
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

/// A popup at `(x, y, w, h)`, repainting every 16 ms when `animated`. Created on the calling thread, which must pump
/// messages: [`pump`] does.
fn window(x: i32, y: i32, w: i32, h: i32, animated: bool) -> HWND {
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
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("dbb_cull_spike"),
            PCWSTR::null(),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .expect("window");
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if animated {
            SetTimer(Some(hwnd), 1, 16, None);
        }
        hwnd
    }
}

/// Lets this thread's windows handle their messages for `ms`.
fn pump(ms: u64) {
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };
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

#[test]
#[ignore = "opens windows on the secondary monitor and captures a mirror; run by hand"]
fn two_windows_side_by_side_hide_the_one_below_them() {
    let Some(mon) = secondary_monitor() else {
        println!("[cull] no secondary monitor: nothing measured");
        return;
    };
    let (x, y) = (mon.x, mon.y);
    let a = window(x + 50, y + 150, 700, 400, true);
    let b = window(x + 100, y + 200, 300, 300, false);
    let c = window(x + 400, y + 200, 300, 300, false);
    let region = Region {
        x: x + 300,
        y: y + 300,
        w: 200,
        h: 100,
    };
    let dest = create_hidden_window(region).expect("mirror window");
    pump(300);
    let ours = [a.0 as isize, b.0 as isize, c.0 as isize];
    let accept = move |h: isize| ours.contains(&h);
    let frames = Arc::new(Mutex::new(0u64));
    let sink = frames.clone();
    // The pixels of the newest mirror frame.
    let latest: Arc<Mutex<Vec<u8>>> = Arc::default();
    let (pixels, reader) = (latest.clone(), Mutex::new(Reader::default()));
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
            let rect = LocalRect {
                x: 0,
                y: 0,
                w: frame.size.0,
                h: frame.size.1,
            };
            let read =
                reader
                    .lock()
                    .unwrap()
                    .read(d3d, &frame.texture, frame.size, rect, Vec::new());
            if let Some(bgra) = read {
                *pixels.lock().unwrap() = bgra;
            }
        },
    )
    .expect("session");
    let mut shown: Vec<Vec<u8>> = Vec::new();
    let name = |h: isize| match h {
        h if h == a.0 as isize => "A (animated, below)",
        h if h == b.0 as isize => "B (still)",
        h if h == c.0 as isize => "C (still)",
        _ => "?",
    };
    for (what, cull) in [
        ("without the union cull", false),
        ("with the union cull", true),
    ] {
        let rules = Rules {
            animating: &|_| false,
            occlusion_cull: cull,
            shadows: true,
            include: Some(&accept),
            skip_process: None,
        };
        let found = behind(dest.0 as isize, region, &[], &rules);
        let list: Vec<&str> = found.entries.iter().map(|e| name(e.hwnd)).collect();
        let mut set = ThumbSet::new(dest.0 as isize, region, true);
        set.apply(&found.entries, &Posing::none());
        pump(500);
        *frames.lock().unwrap() = 0;
        pump(4_000);
        let n = *frames.lock().unwrap();
        println!(
            "[cull] {what:<24}: registered {} {list:?}, {:.1} mirror frames/s while A repaints under B and C",
            set.len(),
            n as f64 / 4.0
        );
        shown.push(latest.lock().unwrap().clone());
        drop(set);
        pump(200);
    }
    drop(session);
    let differing = shown[0]
        .iter()
        .zip(&shown[1])
        .filter(|(p, q)| p != q)
        .count();
    println!(
        "[cull] mirror pixels over the region ({} bytes): {differing} bytes differ between the two lists",
        shown[0].len()
    );
    assert!(!shown[0].is_empty() && shown[0].len() == shown[1].len());
    assert_eq!(differing, 0, "a hidden window shows nothing");
    // SAFETY: our own windows, destroyed on the thread that made them.
    unsafe {
        for h in [a, b, c, dest] {
            let _ = DestroyWindow(h);
        }
    }
}
