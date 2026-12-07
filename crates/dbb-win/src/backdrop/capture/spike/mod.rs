//! Spike (ignored test): can `MinUpdateInterval` change on a running capture session, what does it do to the frame rate,
//! and how long does a change take to reach the handler when the interval is slow and goes back to fast?
//!
//! Own window on the secondary monitor (`SW_SHOWNOACTIVATE`, `WS_EX_NOACTIVATE`, never activated), repainted by a timer; no
//! input, nothing captured but that window.
//!
//! `cargo test -p dbb-win --lib capture::spike -- --ignored --nocapture`
//!
//! Result (2026-12-06, build 26300, 2560x1440 secondary monitor, own 400x300 window repainted by a 16 ms timer):
//!
//! * (a) `SetMinUpdateInterval` works on a running session (S_OK), `MinUpdateInterval` reads back the new value.
//! * (b) animating: 37 frames/s at 1 ms, 10 at 100 ms; still: 0 at both.
//! * (c) at 100 ms the OS does not deliver "100 ms after the last frame": it runs a free-running tick of about
//!   102 ms. A change after a quiet spell reaches the handler at the next tick, 5 to 107 ms later (uniform, mean
//!   about 50 ms), against 5 to 11 ms at 1 ms. Setting the interval back to 1 ms releases a waiting frame at once
//!   (frame made 1 to 5 ms after the call).
//!
//! The same scenarios on the real feed, before and after the slow interval of the quiet spell, are in [`feed`].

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
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::{
            BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect,
            UpdateWindow, PAINTSTRUCT,
        },
        System::{
            LibraryLoader::GetModuleHandleW, Threading::GetCurrentProcess,
            WindowsProgramming::QueryProcessCycleTime,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PostMessageW,
            PostQuitMessage, RegisterClassExW, SetTimer, ShowWindow, TranslateMessage, MSG,
            SW_SHOWNOACTIVATE, WM_APP, WM_CLOSE, WM_DESTROY, WM_PAINT, WM_TIMER, WNDCLASSEXW,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
        },
    },
};

use super::{item_for_window, CaptureSession, D3d, SessionOptions};
use crate::{clock::qpc_100ns, monitor::secondary_monitor};

mod clip;
mod cull;
mod feed;

/// The timer swaps the picture while set.
static ANIMATE: AtomicBool = AtomicBool::new(false);
/// The timer repaints the same picture while set: DWM reports the window as changed, the pixels are the same (an app
/// behind the region that redraws somewhere else).
static BUSY: AtomicBool = AtomicBool::new(false);
/// How often the picture was swapped.
static PHASE: AtomicI64 = AtomicI64::new(0);
/// `qpc_100ns` just before the last on-demand change was drawn.
static CHANGED_AT: AtomicI64 = AtomicI64::new(0);

const WM_CHANGE: u32 = WM_APP + 1;
/// Draws the same picture once.
const WM_SAME: u32 = WM_APP + 2;

/// Draws the picture again, as it is.
fn redraw(hwnd: HWND) {
    // SAFETY: plain calls on our own window, on its thread.
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
        let _ = UpdateWindow(hwnd);
    }
}

fn swap_picture(hwnd: HWND) {
    PHASE.fetch_add(1, Ordering::SeqCst);
    redraw(hwnd);
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            if ANIMATE.load(Ordering::SeqCst) {
                swap_picture(hwnd);
            } else if BUSY.load(Ordering::SeqCst) {
                redraw(hwnd);
            }
            LRESULT(0)
        }
        WM_CHANGE => {
            CHANGED_AT.store(qpc_100ns(), Ordering::SeqCst);
            swap_picture(hwnd);
            LRESULT(0)
        }
        WM_SAME => {
            CHANGED_AT.store(qpc_100ns(), Ordering::SeqCst);
            redraw(hwnd);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: the paint cycle of our own window; the brush is deleted after use.
            unsafe {
                let dc = BeginPaint(hwnd, &mut ps);
                let red = PHASE.load(Ordering::SeqCst) % 2 == 0;
                let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(if red {
                    0x0000FF
                } else {
                    0xFF0000
                }));
                FillRect(dc, &ps.rcPaint, brush);
                let _ = DeleteObject(brush.into());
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

/// The stage: a window on its own thread (400 x 300); returns its handle and the thread.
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
                lpszClassName: w!("dbb_interval_spike"),
                ..Default::default()
            };
            RegisterClassExW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("dbb_interval_spike"),
                PCWSTR::null(),
                WS_POPUP | WS_VISIBLE,
                x,
                y,
                400,
                300,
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

fn process_cycles() -> u64 {
    let mut c = 0u64;
    // SAFETY: the pseudo handle of this process; `c` is a live local.
    let _ = unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut c) };
    c
}

/// Frames the handler saw: (frame time, handler time), 100 ns QPC.
type Log = Arc<Mutex<Vec<(i64, i64)>>>;

fn measure(session: &CaptureSession, log: &Log, interval: i64, secs: u64, what: &str) {
    session.set_min_update_interval(interval).expect("set");
    std::thread::sleep(Duration::from_millis(300));
    log.lock().unwrap().clear();
    let c0 = process_cycles();
    std::thread::sleep(Duration::from_secs(secs));
    let c1 = process_cycles();
    let n = log.lock().unwrap().len();
    println!(
        "[spike] {what}: interval {} ms (read back {} ms): {:.1} frames/s, {:.0} Mcyc/s of this process",
        interval as f64 / 10_000.0,
        session.min_update_interval().expect("get") as f64 / 10_000.0,
        n as f64 / secs as f64,
        (c1 - c0) as f64 / secs as f64 / 1e6,
    );
}

/// Draws one change now; the time just before it was drawn.
fn change(hwnd: isize) -> i64 {
    draw(hwnd, WM_CHANGE)
}

/// Draws the same picture once (DWM reports it as changed, the pixels are the same); the time just before.
fn draw_same(hwnd: isize) -> i64 {
    draw(hwnd, WM_SAME)
}

fn draw(hwnd: isize, message: u32) -> i64 {
    let before = CHANGED_AT.load(Ordering::SeqCst);
    // SAFETY: posts to our own window.
    unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), message, WPARAM(0), LPARAM(0)) }
        .expect("post");
    while CHANGED_AT.load(Ordering::SeqCst) == before {
        std::thread::yield_now();
    }
    CHANGED_AT.load(Ordering::SeqCst)
}

/// Milliseconds from `at` to the handler call of the first frame made after it.
fn arrival(log: &Log, at: i64) -> Option<f64> {
    let log = log.lock().unwrap();
    log.iter()
        .find(|(frame_time, _)| *frame_time >= at)
        .map(|(_, arrived)| (*arrived - at) as f64 / 10_000.0)
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// (c): what a change costs at the slow interval, by how long ago the last frame was; and what the switch back does.
fn latency_experiments(session: &CaptureSession, log: &Log, hwnd: isize) {
    const SLOW: i64 = 1_000_000;
    const FAST: i64 = 10_000;
    for round in 0..4 {
        session.set_min_update_interval(FAST).expect("set");
        pause(400);
        let at = change(hwnd);
        pause(150);
        println!(
            "[spike] (c) r{round} fast interval, quiet 400 ms: {:?} ms",
            arrival(log, at)
        );
        for gap in [20u64, 60, 100, 140, 300] {
            session.set_min_update_interval(SLOW).expect("set");
            pause(400);
            log.lock().unwrap().clear();
            let first = change(hwnd);
            pause(gap);
            let second = change(hwnd);
            pause(350);
            println!(
                "[spike] (c) r{round} slow: change, then another {gap} ms later: first {:?} ms, second {:?} ms",
                arrival(log, first),
                arrival(log, second),
            );
        }
        // Slow, quiet, one change; at +20 ms the interval goes back to fast.
        for reissue in [false, true] {
            session.set_min_update_interval(SLOW).expect("set");
            pause(400);
            if reissue {
                session.set_min_update_interval(SLOW).expect("set again");
            }
            log.lock().unwrap().clear();
            let at = change(hwnd);
            pause(20);
            session.set_min_update_interval(FAST).expect("set fast");
            pause(300);
            println!(
                "[spike] (c) r{round} slow (set again before: {reissue}), one change, fast again at +20 ms: {:?} ms; frames after it {}",
                arrival(log, at),
                log.lock().unwrap().len(),
            );
        }
    }
}

#[test]
#[ignore = "opens a window on the secondary monitor and captures it; run by hand"]
fn min_update_interval_on_a_running_session() {
    let Some(mon) = secondary_monitor() else {
        println!("[spike] no secondary monitor: nothing measured");
        return;
    };
    let (hwnd, thread) = stage(mon.x + 100, mon.y + 100);
    let d3d = D3d::new().expect("d3d");
    let item = item_for_window(hwnd).expect("item");
    let log: Log = Arc::default();
    let sink = log.clone();
    let session = CaptureSession::start(
        d3d,
        item,
        SessionOptions {
            min_update_100ns: Some(10_000),
            buffers: 4,
            every_frame: false,
            dirty_report: true,
        },
        move |_, frame| sink.lock().unwrap().push((frame.time, qpc_100ns())),
    )
    .expect("session");
    println!(
        "[spike] (a) session started with 1 ms; MinUpdateInterval reads {} ms",
        session.min_update_interval().expect("get") as f64 / 10_000.0
    );
    match session.set_min_update_interval(1_000_000) {
        Ok(()) => println!(
            "[spike] (a) set to 100 ms on the running session: ok, reads back {} ms",
            session.min_update_interval().expect("get") as f64 / 10_000.0
        ),
        Err(e) => println!("[spike] (a) set on the running session FAILED: {e}"),
    }
    // (b) rate while the window repaints every 16 ms.
    ANIMATE.store(true, Ordering::SeqCst);
    measure(&session, &log, 10_000, 4, "(b) animating");
    measure(&session, &log, 1_000_000, 4, "(b) animating");
    measure(&session, &log, 10_000, 4, "(b) animating");
    ANIMATE.store(false, Ordering::SeqCst);
    // Quiet baseline: the window does not repaint.
    measure(&session, &log, 10_000, 3, "(b) still    ");
    measure(&session, &log, 1_000_000, 3, "(b) still    ");
    latency_experiments(&session, &log, hwnd);
    drop(session);
    close_stage(hwnd, thread);
}

/// Closes the stage window and waits for its thread.
fn close_stage(hwnd: isize, thread: std::thread::JoinHandle<()>) {
    // SAFETY: our own window: a close message makes its thread destroy it and end the loop.
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    thread.join().expect("stage thread");
}
