//! Desktop check of `dbb_win::frame_clock` (about 4.5 s, no window on screen, no input, no activation).
//!
//! A message-only window (it has no visuals and never shows) receives the frame messages of a clock
//! that runs for 2 s. Prints messages per second, the measured period, the jitter of the compositor
//! ticks, how late the messages arrive after their tick, and the clock thread's wake-ups during 2 s
//! after the clock was parked (must be 0). Exit code 1 when the parked clock woke up.
//!
//! `cargo run -p dbb-win --example frame_clock`

use std::time::{Duration, Instant};

use dbb_win::{
    clock::qpc_100ns,
    frame_clock::{Frame, FrameClock, FrameClockOptions},
};
use windows::{
    core::w,
    Win32::{
        Foundation::HWND,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, MsgWaitForMultipleObjects,
            PeekMessageW, TranslateMessage, HWND_MESSAGE, MSG, PM_REMOVE, QS_ALLINPUT,
            WINDOW_EX_STYLE, WM_APP, WS_OVERLAPPED,
        },
    },
};

const WM_FRAME: u32 = WM_APP + 1;

/// Pumps messages for `duration`; frame messages go to `on_frame` (after the acknowledgement).
fn pump(hwnd: HWND, clock: &FrameClock, duration: Duration, mut on_frame: impl FnMut(Frame, i64)) {
    let end = Instant::now() + duration;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        // SAFETY: no handles; wakes for any message or when the time is up.
        unsafe { MsgWaitForMultipleObjects(None, false, left.as_millis() as u32, QS_ALLINPUT) };
        let mut msg = MSG::default();
        // SAFETY: `msg` is a live local; the window belongs to this thread.
        while unsafe { PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_FRAME {
                let arrived = qpc_100ns();
                if clock.ack(msg.lParam) {
                    on_frame(Frame::from_message(msg.wParam, msg.lParam), arrived);
                }
            } else {
                // SAFETY: the message came from the queue.
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

fn ms(t: f64) -> f64 {
    t / 10_000.0
}

/// A message-only window: it has no visuals and never shows.
fn create_window() -> HWND {
    // SAFETY: plain calls; a message-only window of the system's STATIC class.
    unsafe {
        let module = GetModuleHandleW(None).expect("module");
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("frame-clock-check"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(module.into()),
            None,
        )
    }
    .expect("window")
}

/// Prints the spacing of the compositor ticks that were posted.
fn print_tick_spacing(frames: &[(Frame, i64)]) {
    let gaps: Vec<f64> = frames
        .windows(2)
        .filter(|w| !w[0].0.from_timeout && !w[1].0.from_timeout)
        .map(|w| (w[1].0.target - w[0].0.target) as f64)
        .collect();
    if !gaps.is_empty() {
        let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
        let var = gaps.iter().map(|g| (g - mean).powi(2)).sum::<f64>() / gaps.len() as f64;
        let max = gaps.iter().fold(0.0f64, |a, g| a.max(*g));
        println!(
            "tick spacing (posted frames; ticks dropped while a message was unhandled make multiples): mean {:.3} ms, sd {:.3} ms, max {:.3} ms",
            ms(mean),
            ms(var.sqrt()),
            ms(max)
        );
    }
}

/// Prints how late the messages arrived after their tick.
fn print_arrival_delay(frames: &[(Frame, i64)]) {
    let mut late: Vec<f64> = frames
        .iter()
        .map(|(f, arrived)| (arrived - f.target) as f64)
        .collect();
    if !late.is_empty() {
        late.sort_by(|a, b| a.total_cmp(b));
        println!(
            "message arrival after its tick: median {:.3} ms, p99 {:.3} ms, max {:.3} ms",
            ms(late[late.len() / 2]),
            ms(late[(late.len() * 99 / 100).min(late.len() - 1)]),
            ms(late[late.len() - 1])
        );
    }
}

fn main() {
    let hwnd = create_window();

    let clock = FrameClock::new(hwnd, WM_FRAME, FrameClockOptions::default()).expect("clock");

    // Parked: nothing for 0.5 s.
    pump(hwnd, &clock, Duration::from_millis(500), |_, _| {});
    let parked_before = clock.stats();
    println!(
        "parked 0.5 s before start: wakeups {}, posted {}",
        parked_before.wakeups, parked_before.posted
    );

    // Running for 2 s.
    let mut frames: Vec<(Frame, i64)> = Vec::new();
    let started = Instant::now();
    clock.acquire();
    pump(hwnd, &clock, Duration::from_secs(2), |f, arrived| {
        frames.push((f, arrived))
    });
    clock.release();
    let secs = started.elapsed().as_secs_f64();
    // Let a message that was already posted drain, then count from a settled state.
    pump(hwnd, &clock, Duration::from_millis(100), |_, _| {});

    let timeouts = frames.iter().filter(|(f, _)| f.from_timeout).count();
    println!(
        "running {secs:.2} s: {} messages ({:.1}/s), {timeouts} from timeouts",
        frames.len(),
        frames.len() as f64 / secs
    );
    let stats = clock.stats();
    println!(
        "thread: wakeups {}, posted {}, compositor ticks {}, timeout ticks {}, skipped {}",
        stats.wakeups, stats.posted, stats.clock_ticks, stats.timeout_ticks, stats.skipped
    );
    if let Some((last, _)) = frames.last() {
        println!(
            "measured period: {:.3} ms ({:.1} Hz)",
            ms(last.period as f64),
            1e7 / last.period as f64
        );
    }
    print_tick_spacing(&frames);
    print_arrival_delay(&frames);

    // Parked again: 2 s with no wake-up.
    let before = clock.stats();
    pump(hwnd, &clock, Duration::from_secs(2), |_, _| {
        println!("unexpected frame message while parked")
    });
    let after = clock.stats();
    let woke = after.wakeups - before.wakeups;
    let posted = after.posted - before.posted;
    println!("parked 2 s after stop: wakeups {woke}, posted {posted}");

    drop(clock);
    // SAFETY: the window was made above on this thread.
    let _ = unsafe { DestroyWindow(hwnd) };
    if woke != 0 || posted != 0 {
        std::process::exit(1);
    }
}
