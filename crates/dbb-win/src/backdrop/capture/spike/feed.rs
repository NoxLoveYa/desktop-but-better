//! Measurement (ignored test): the real [`WindowFeed`] on the stage window, before (`idle_slow` off: the capture interval
//! stays at 1 ms) and after (the interval follows the quiet spell, [`Pace`](crate::backdrop::gate::Pace)).
//!
//! Own window on the secondary monitor (`SW_SHOWNOACTIVATE`, `WS_EX_NOACTIVATE`, never activated), no input, nothing
//! captured but that window; the GPU path with the pixel gate and the 100 ms recheck, as the product runs it.
//!
//! `cargo test -p dbb-win --lib capture::spike::feed -- --ignored --nocapture`
//!
//! Result (2026-12-06, build 26300, 2560x1440 secondary monitor, own 400x300 window; ms from the draw to the owner's wake,
//! mean of 12, old / new; two runs each, the same within 1 ms):
//!
//! * (A) a change after 500 ms of silence: 7.0 / 7.5.
//! * (B) a change 20, 60, 90 ms after a "same" verdict: 89.7 / 81.6, 50.2 / 41.1, 20.5 / 12.9 (published at the end of the
//!   100 ms spell either way; new is not later).
//! * (C) a region move (tracker write, then the frame of the relayout): 8.1 / 7.7; 72.0 without the hook.
//! * (D1) the same pixels repainted every 16 ms: 38.0 / 9.8 OS frames/s (34 dropped unchecked/s and 9.5 checked/s before;
//!   9.8 checked/s after), nothing published; 47 / 40 Mcycles/s of the whole test process (the stage's own repaints
//!   included).
//! * (D2) the same with a real change every 230 ms (40 changes, all published): 41.4 / 13.5 OS frames/s; latency mean 68.6
//!   / 59.5, p90 105.2 / 94.5, max 114.9 / 101.3. (A single 154 ms max showed once in a 13-change run of a low-priority
//!   process on a busy desktop; not seen again in 40 more.)

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use windows::Win32::System::{
    Threading::GetCurrentProcess, WindowsProgramming::QueryProcessCycleTime,
};

use super::{change, close_stage, draw_same, pause, stage, BUSY};
use crate::{
    backdrop::{
        feed::{FeedKeep, FeedParams, LaidOut, Steps, WindowFeed},
        geometry::Region,
        share::GpuHandles,
        source::{SourceCounters, Wake},
    },
    clock::qpc_100ns,
    monitor::secondary_monitor,
};

const MS: f64 = 10_000.0;
/// Real changes of (D2) and the pause after each (not a multiple of the 100 ms tick, so the phases are scanned).
const CHANGES: usize = 40;
const STEP_MS: u64 = 230;

/// Publish times (`qpc_100ns` at each wake-up of the owner).
type Wakes = Arc<Mutex<Vec<i64>>>;

struct Rig {
    feed: WindowFeed,
    counters: Arc<SourceCounters>,
    wakes: Wakes,
    laid: Arc<LaidOut>,
    region: Region,
}

impl Rig {
    fn start(handles: &GpuHandles, hwnd: isize, region: Region, idle_slow: bool) -> Option<Self> {
        let monitor = secondary_monitor()?;
        let wakes: Wakes = Arc::default();
        let sink = wakes.clone();
        let laid = Arc::new(LaidOut::new(region));
        let counters = Arc::new(SourceCounters::default());
        let params = FeedParams {
            hwnd,
            region,
            tag: laid.clone(),
            monitor,
            wake: Wake::new(move || sink.lock().unwrap().push(qpc_100ns())),
            gpu: Some(GpuHandles {
                device: handles.device.clone(),
                token: handles.token.clone(),
            }),
            tap: None,
            interval_100ns: 10_000,
            pixel_gate: true,
            recheck_100ns: 1_000_000,
            probe: None,
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        let feed = WindowFeed::start_with(
            params,
            counters.clone(),
            &mut FeedKeep::default(),
            &mut Steps::default(),
            idle_slow,
        )
        .expect("feed");
        Some(Self {
            feed,
            counters,
            wakes,
            laid,
            region,
        })
    }

    /// The owner takes what was published (and lets go of it).
    fn drain(&mut self) {
        while self.feed.take().is_some() {}
    }

    /// Milliseconds from `at` to the first publish after it, if one came.
    fn latency(&self, at: i64) -> Option<f64> {
        let wakes = self.wakes.lock().unwrap();
        wakes
            .iter()
            .find(|w| **w >= at)
            .map(|w| (*w - at) as f64 / MS)
    }

    /// Waits until the counter `n` of the feed grows past `before` (at most 500 ms).
    fn wait_for(&self, before: u64, n: impl Fn(&SourceCounters) -> u64) -> bool {
        let started = Instant::now();
        while n(&self.counters) <= before {
            if started.elapsed() > Duration::from_millis(500) {
                return false;
            }
            std::thread::yield_now();
        }
        true
    }

    /// One "same pixels" verdict: the window is drawn again as it is and the handler says unchanged. Returns when it did.
    fn same_verdict(&self, hwnd: isize) -> bool {
        let before = self.counters.unchanged();
        draw_same(hwnd);
        self.wait_for(before, SourceCounters::unchanged)
    }
}

fn stats(label: &str, ms: &[f64]) -> String {
    if ms.is_empty() {
        return format!("{label}: no publish");
    }
    let mean = ms.iter().sum::<f64>() / ms.len() as f64;
    let max = ms.iter().cloned().fold(0.0, f64::max);
    let min = ms.iter().cloned().fold(f64::MAX, f64::min);
    let mut sorted = ms.to_vec();
    sorted.sort_by(f64::total_cmp);
    let p90 = sorted[(sorted.len() * 9 / 10).min(sorted.len() - 1)];
    format!(
        "{label}: n {} min {min:.1} mean {mean:.1} p90 {p90:.1} max {max:.1} ms",
        ms.len()
    )
}

fn process_cycles() -> u64 {
    let mut c = 0u64;
    // SAFETY: the pseudo handle of this process; `c` is a live local.
    let _ = unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut c) };
    c
}

/// A change drawn `gap_ms` after a "same" verdict: how long until the glass is woken.
fn change_after_same(rig: &mut Rig, hwnd: isize, gap_ms: u64, rounds: usize) -> Vec<f64> {
    let mut out = Vec::new();
    for _ in 0..rounds {
        pause(400);
        rig.drain();
        if !rig.same_verdict(hwnd) {
            continue;
        }
        pause(gap_ms);
        let at = change(hwnd);
        pause(250);
        out.extend(rig.latency(at));
        rig.drain();
    }
    out
}

fn scenarios(rig: &mut Rig, hwnd: isize, name: &str) {
    // The first frame: published whatever it looks like.
    change(hwnd);
    pause(500);
    rig.drain();
    for _ in 0..3 {
        let at = change(hwnd);
        pause(300);
        println!("[idle] {name}: warm-up change {:?} ms", rig.latency(at));
        rig.drain();
    }
    // (A) a change after silence: a "same" verdict, then nothing for 500 ms.
    let mut silent = Vec::new();
    for _ in 0..12 {
        pause(300);
        rig.drain();
        if !rig.same_verdict(hwnd) {
            continue;
        }
        pause(500);
        let at = change(hwnd);
        pause(250);
        silent.extend(rig.latency(at));
        rig.drain();
    }
    println!(
        "[idle] {name} (A) change after silence      {}",
        stats("", &silent)
    );
    // (B) a change inside the window: 20, 60 and 90 ms after the "same" verdict.
    for gap in [20u64, 60, 90] {
        let l = change_after_same(rig, hwnd, gap, 12);
        println!(
            "[idle] {name} (B) change {gap:>2} ms after same  {}",
            stats("", &l)
        );
    }
    // (C) a region move while the interval is slow: the tracker's write, then the frame that the relayout makes.
    for hook in [true, false] {
        if !hook && name != "new" {
            continue;
        }
        let mut moved = Vec::new();
        for round in 0..12 {
            pause(400);
            rig.drain();
            if !rig.same_verdict(hwnd) {
                continue;
            }
            pause(30);
            let to = Region {
                x: rig.region.x + 1 + (round % 2),
                ..rig.region
            };
            let at = qpc_100ns();
            if hook {
                rig.laid.set(to);
            } else {
                *rig.laid.lock().unwrap() = to;
            }
            draw_same(hwnd);
            pause(250);
            moved.extend(rig.latency(at));
            rig.drain();
        }
        let label = if hook {
            "region move"
        } else {
            "region move, no hook"
        };
        println!("[idle] {name} (C) {label:<20} {}", stats("", &moved));
    }
}

/// (D) a busy window behind the region: the same pixels repainted every 16 ms for 4 s, then the same with a real change
/// every 300 ms (the latency of each change).
fn busy(rig: &mut Rig, hwnd: isize, name: &str) {
    pause(400);
    rig.drain();
    BUSY.store(true, Ordering::SeqCst);
    pause(400);
    let secs = 4.0;
    let (os0, skip0, unch0, pub0) = (
        rig.counters.os_frames(),
        rig.counters.recheck_skipped(),
        rig.counters.unchanged(),
        rig.counters.published(),
    );
    let sets0 = rig.feed.interval_sets();
    let c0 = process_cycles();
    pause(4_000);
    let c1 = process_cycles();
    println!(
        "[idle] {name} (D1) busy, same pixels: {:.1} os frames/s, {:.1} unchecked/s, {:.1} checked-same/s, {:.1} published/s, {:?} interval sets, {:.0} Mcyc/s",
        (rig.counters.os_frames() - os0) as f64 / secs,
        (rig.counters.recheck_skipped() - skip0) as f64 / secs,
        (rig.counters.unchanged() - unch0) as f64 / secs,
        (rig.counters.published() - pub0) as f64 / secs,
        rig.feed.interval_sets().zip(sets0).map(|(a, b)| a - b),
        (c1 - c0) as f64 / secs / 1e6,
    );
    // (D2) the same, with a real change every 300 ms.
    let (os0, pub0) = (rig.counters.os_frames(), rig.counters.published());
    let mut at = Vec::new();
    for _ in 0..CHANGES {
        at.push(change(hwnd));
        pause(STEP_MS);
    }
    let published = rig.counters.published() - pub0;
    let l: Vec<f64> = at.iter().filter_map(|a| rig.latency(*a)).collect();
    println!(
        "[idle] {name} (D2) busy + a change every {STEP_MS} ms: {:.1} os frames/s, {published} published for {} changes; {}",
        (rig.counters.os_frames() - os0) as f64 / (CHANGES as f64 * STEP_MS as f64 / 1000.0),
        at.len(),
        stats("latency", &l),
    );
    BUSY.store(false, Ordering::SeqCst);
    pause(400);
    rig.drain();
}

#[test]
#[ignore = "opens a window on the secondary monitor and captures it; run by hand"]
fn idle_interval_before_and_after() {
    let Some(mon) = secondary_monitor() else {
        println!("[idle] no secondary monitor: nothing measured");
        return;
    };
    let Ok(gpu) = dbb_glass::Gpu::new(wgpu::Backends::DX12) else {
        println!("[idle] no DX12 adapter: nothing measured");
        return;
    };
    let handles = GpuHandles {
        device: gpu.device.clone(),
        token: None,
    };
    let (hwnd, thread) = stage(mon.x + 100, mon.y + 100);
    let region = Region {
        x: mon.x + 100,
        y: mon.y + 100,
        w: 400,
        h: 300,
    };
    for (name, idle_slow) in [("old", false), ("new", true)] {
        let Some(mut rig) = Rig::start(&handles, hwnd, region, idle_slow) else {
            break;
        };
        println!("[idle] --- {name} ---");
        scenarios(&mut rig, hwnd, name);
        busy(&mut rig, hwnd, name);
        println!(
            "[idle] {name}: os {} published {} unchanged {} unchecked {} interval sets {:?}",
            rig.counters.os_frames(),
            rig.counters.published(),
            rig.counters.unchanged(),
            rig.counters.recheck_skipped(),
            rig.feed.interval_sets()
        );
        drop(rig);
    }
    close_stage(hwnd, thread);
}
