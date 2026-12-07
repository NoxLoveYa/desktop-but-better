//! Spike (ignored test) for `docs/gpu-pass.md` item 1: does DWM mark a thumbnail's mirror dirty only when the part of the
//! source inside `rcSource` changes?
//!
//! Own stage window on the secondary monitor (`WS_EX_NOACTIVATE`, `SW_SHOWNOACTIVATE`, never activated, no input): its
//! left half repaints every 16 ms (or its right half, as the control), the other half never. A mirror-kind window off every
//! monitor ([`create_hidden_window`]) shows a thumbnail of the stage over its right half (the part that never changes),
//! once with the whole stage as `rcSource` (what `layout_thumbnail` sends today) and once clipped to the part the mirror
//! shows. A capture session on the mirror counts the frames it delivers.
//!
//! `cargo test -p dbb-win --lib capture::spike::clip -- --ignored --nocapture`
//!
//! Result (2026-12-07, build 26300, 2560x1440 secondary monitor, 400x300 stage repainted every 16 ms, mirror 150x200 over
//! the static half, 1 ms capture interval): **clipping does not help.** The mirror delivered 38 frames/s whether the
//! repainting half was outside the shown part or inside it, with `rcSource` the whole stage or clipped to the shown part
//! (destination clipped by the same amount); none of the frames reported an empty dirty rectangle, and 0 frames/s when
//! nothing repainted. DWM marks a mirror dirty when the source window changes anywhere, not when `rcSource` does, so
//! item 1 of `docs/gpu-pass.md` was not built.

use std::{
    sync::{
        atomic::{AtomicBool, AtomicI64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::{
            Dwm::{
                DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
                DWM_THUMBNAIL_PROPERTIES,
            },
            Gdi::{
                BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect,
                PAINTSTRUCT,
            },
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
            PostMessageW, PostQuitMessage, RegisterClassExW, SetTimer, ShowWindow,
            TranslateMessage, MSG, SW_SHOWNOACTIVATE, WM_CLOSE, WM_DESTROY, WM_PAINT, WM_TIMER,
            WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
        },
    },
};

use super::{item_for_window, CaptureSession, D3d, SessionOptions};
use crate::{
    backdrop::{
        geometry::{Rect, Region},
        mirror_window::create_hidden_window,
    },
    monitor::secondary_monitor,
};

const STAGE_W: i32 = 400;
const STAGE_H: i32 = 300;

/// Which half repaints: 0 none, 1 left, 2 right.
static ANIMATED: AtomicI64 = AtomicI64::new(0);
static PHASE: AtomicI64 = AtomicI64::new(0);
static LEFT_ONLY: AtomicBool = AtomicBool::new(true);

fn half(left: bool) -> RECT {
    let (l, r) = if left {
        (0, STAGE_W / 2)
    } else {
        (STAGE_W / 2, STAGE_W)
    };
    RECT {
        left: l,
        top: 0,
        right: r,
        bottom: STAGE_H,
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            let which = ANIMATED.load(Ordering::SeqCst);
            if which != 0 {
                PHASE.fetch_add(1, Ordering::SeqCst);
                // Only the animated half is invalidated: the other half is never drawn again.
                // SAFETY: plain call on our own window with a live rectangle.
                let _ = unsafe { InvalidateRect(Some(hwnd), Some(&half(which == 1)), false) };
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: the paint cycle of our own window; every brush is deleted after use.
            unsafe {
                let dc = BeginPaint(hwnd, &mut ps);
                let phase = PHASE.load(Ordering::SeqCst);
                let fill = |r: &RECT, color: u32| {
                    let brush = CreateSolidBrush(COLORREF(color));
                    FillRect(dc, r, brush);
                    let _ = DeleteObject(brush.into());
                };
                let alt = |a: u32, b: u32| if phase % 2 == 0 { a } else { b };
                let (l, r) = (half(true), half(false));
                fill(
                    &l,
                    if LEFT_ONLY.load(Ordering::SeqCst) {
                        alt(0x0000FF, 0xFF0000)
                    } else {
                        0x00AA00
                    },
                );
                fill(
                    &r,
                    if LEFT_ONLY.load(Ordering::SeqCst) {
                        0x00AA00
                    } else {
                        alt(0x0000FF, 0xFF0000)
                    },
                );
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: the default handling of a message we did not take.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn stage(x: i32, y: i32) -> (isize, std::thread::JoinHandle<()>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        // SAFETY: plain window creation and a message loop on this thread.
        unsafe {
            let instance = GetModuleHandleW(None).expect("module");
            let class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                lpszClassName: w!("dbb_clip_spike"),
                ..Default::default()
            };
            RegisterClassExW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("dbb_clip_spike"),
                PCWSTR::null(),
                WS_POPUP | WS_VISIBLE,
                x,
                y,
                STAGE_W,
                STAGE_H,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .expect("window");
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetTimer(Some(hwnd), 1, 16, None);
            tx.send(hwnd.0 as isize).expect("send");
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    });
    (rx.recv().expect("window"), thread)
}

fn rc(r: Rect) -> RECT {
    RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// Shows the part `source` (stage coordinates) of the stage at the mirror's top-left corner, 1:1.
fn show(thumb: isize, source: Rect) {
    let props = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: 0x1 | 0x2 | 0x4 | 0x8,
        rcDestination: RECT {
            left: 0,
            top: 0,
            right: source.width(),
            bottom: source.height(),
        },
        rcSource: rc(source),
        opacity: 255,
        fVisible: true.into(),
        fSourceClientAreaOnly: false.into(),
    };
    // SAFETY: a live thumbnail handle and a valid description.
    unsafe { DwmUpdateThumbnailProperties(thumb, &props) }.expect("update thumbnail");
}

/// Frames a second the capture delivered, and how many of them reported no dirty rectangle.
fn count(frames: &Arc<Mutex<(u64, u64)>>, secs: u64) -> (f64, f64) {
    *frames.lock().unwrap() = (0, 0);
    std::thread::sleep(Duration::from_secs(secs));
    let (all, clean) = *frames.lock().unwrap();
    (all as f64 / secs as f64, clean as f64 / secs as f64)
}

#[test]
#[ignore = "opens a window on the secondary monitor and captures a mirror; run by hand"]
fn a_clipped_source_makes_the_mirror_dirty_only_for_what_it_shows() {
    let Some(mon) = secondary_monitor() else {
        println!("[clip] no secondary monitor: nothing measured");
        return;
    };
    let (stage_h, thread) = stage(mon.x + 100, mon.y + 100);
    // The mirror shows the 150 x 200 part of the stage that starts at (220, 50): inside the right half.
    let shown = Rect {
        left: 220,
        top: 50,
        right: 370,
        bottom: 250,
    };
    let region = Region {
        x: mon.x + 100 + shown.left,
        y: mon.y + 100 + shown.top,
        w: shown.width() as u32,
        h: shown.height() as u32,
    };
    let dest = create_hidden_window(region).expect("mirror window");
    // SAFETY: two live windows of this process.
    let thumb = unsafe { DwmRegisterThumbnail(dest, HWND(stage_h as *mut _)) }.expect("thumbnail");
    let frames = Arc::new(Mutex::new((0u64, 0u64)));
    let sink = frames.clone();
    let session = CaptureSession::start(
        D3d::new().expect("d3d"),
        item_for_window(dest.0 as isize).expect("item"),
        SessionOptions {
            min_update_100ns: Some(10_000),
            buffers: 4,
            every_frame: false,
            dirty_report: true,
        },
        move |_, frame| {
            let mut n = sink.lock().unwrap();
            n.0 += 1;
            n.1 += u64::from(frame.dirty_count == Some(0));
        },
    )
    .expect("session");
    let whole = Rect {
        left: 0,
        top: 0,
        right: STAGE_W,
        bottom: STAGE_H,
    };
    for (what, animated_left, which) in [
        ("animating OUTSIDE the shown part (left half)", true, 1),
        ("animating INSIDE the shown part (right half)", false, 2),
        ("not animating", true, 0),
    ] {
        LEFT_ONLY.store(animated_left, Ordering::SeqCst);
        ANIMATED.store(which, Ordering::SeqCst);
        for (clip, name) in [
            (false, "whole window as rcSource"),
            (true, "rcSource clipped"),
        ] {
            if clip {
                show(thumb, shown);
            } else {
                // The whole stage as the source, placed so that the shown part lands on the mirror: the destination is
                // the stage at minus the shown part's origin, DWM clips it to the mirror.
                let props = DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: 0x1 | 0x2 | 0x4 | 0x8,
                    rcDestination: RECT {
                        left: -shown.left,
                        top: -shown.top,
                        right: STAGE_W - shown.left,
                        bottom: STAGE_H - shown.top,
                    },
                    rcSource: rc(whole),
                    opacity: 255,
                    fVisible: true.into(),
                    fSourceClientAreaOnly: false.into(),
                };
                // SAFETY: a live thumbnail handle and a valid description.
                unsafe { DwmUpdateThumbnailProperties(thumb, &props) }.expect("update");
            }
            std::thread::sleep(Duration::from_millis(500));
            let (fps, clean) = count(&frames, 4);
            println!("[clip] {what:<46} {name:<26}: {fps:5.1} mirror frames/s, {clean:5.1} with no dirty rectangle");
        }
    }
    ANIMATED.store(0, Ordering::SeqCst);
    drop(session);
    // SAFETY: the thumbnail and the windows are ours; the stage's thread ends with its window.
    unsafe {
        let _ = DwmUnregisterThumbnail(thumb);
        let _ = DestroyWindow(dest);
        let _ = PostMessageW(
            Some(HWND(stage_h as *mut _)),
            WM_CLOSE,
            WPARAM(0),
            LPARAM(0),
        );
    }
    thread.join().expect("stage thread");
}
