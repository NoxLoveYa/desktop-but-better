//! Spike S1c (docs/shell-design.md 4.3, 9): which monitor is the cursor on, and how fast do we learn it?
//!
//! Two sources run side by side, each on its own message-loop thread:
//! - `hook`: out-of-context WinEvent hook on EVENT_OBJECT_LOCATIONCHANGE; the callback keeps OBJID_CURSOR events.
//! - `raw`:  raw input (mouse, RIDEV_INPUTSINK) into a message-only window.
//!
//! Callbacks only count, bucket the interval to the previous event, and note a monitor change (GetCursorPos +
//! MonitorFromPoint, the work the real dock-follow callback would do).
//!
//! Modes:
//!   cursor-probe --watch N [--source hook|raw|both] [--quiet]   owner run: move the mouse, summary after N s
//!   cursor-probe --scripted                                      up to 3 s of announced SetCursorPos/SendInput moves
//!
//! Idle cost: `--watch 10 --quiet` with the mouse untouched.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize, AtomicU64, Ordering::Relaxed};
use std::sync::{mpsc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, MonitorFromPoint, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId};
use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::{RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_INPUTSINK};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClassNameW, GetCursorPos, GetMessageW,
    GetSystemMetrics, PostThreadMessageW, RegisterClassW, SetCursorPos, TranslateMessage,
    EVENT_OBJECT_LOCATIONCHANGE, HWND_MESSAGE, MSG, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WINDOW_EX_STYLE, WINDOW_STYLE, WINEVENT_OUTOFCONTEXT,
    WM_INPUT, WM_QUIT, WNDCLASSW,
};

/// OBJID_CURSOR (docs: Cursor object). Written as a literal so the comparison is on a plain i32.
const OBJID_CURSOR: i32 = -9;
/// Interval buckets between two events of one source, upper bounds in microseconds (last bucket: more).
const BUCKETS_US: [u64; 6] = [500, 1000, 1500, 2500, 5000, 20000];

// ---------------------------------------------------------------------------------------------------------
// Counters shared between the source threads (callbacks) and the main thread.

struct Source {
    name: &'static str,
    /// Events that count: hook = OBJID_CURSOR location changes, raw = WM_INPUT.
    events: AtomicU64,
    /// Hook only: location changes of any other object (the OS delivers them; the filter is ours).
    other: AtomicU64,
    /// Hook only: all location changes by idObject (index = -idObject for 0..=14, 15 = anything else).
    by_id: [AtomicU64; 16],
    /// Intervals between consecutive counting events.
    hist: [AtomicU64; 7],
    last_qpc: AtomicI64,
    last_mon: AtomicIsize,
    /// Hook only: sum and max of GetTickCount() - dwmsEventTime, in ms (15 ms tick resolution).
    lag_sum_ms: AtomicU64,
    lag_max_ms: AtomicU64,
    /// Monitor changes: (qpc, monitor handle).
    changes: Mutex<Vec<(i64, isize)>>,
    /// Cycles the source thread used between starting its loop and leaving it.
    cycles: AtomicU64,
    /// Scripted test only: every counting event (qpc, monitor the callback saw).
    log_all: AtomicBool,
    all: Mutex<Vec<(i64, isize)>>,
}

#[allow(clippy::declare_interior_mutable_const)]
const Z: AtomicU64 = AtomicU64::new(0);

impl Source {
    const fn new(name: &'static str) -> Self {
        Source {
            name,
            events: Z,
            other: Z,
            by_id: [Z; 16],
            hist: [Z; 7],
            last_qpc: AtomicI64::new(0),
            last_mon: AtomicIsize::new(0),
            lag_sum_ms: Z,
            lag_max_ms: Z,
            changes: Mutex::new(Vec::new()),
            cycles: Z,
            log_all: AtomicBool::new(false),
            all: Mutex::new(Vec::new()),
        }
    }

    fn reset(&self) {
        for c in [&self.events, &self.other, &self.lag_sum_ms, &self.lag_max_ms, &self.cycles] {
            c.store(0, Relaxed);
        }
        for i in 0..SLOTS {
            OFF_KEY[i].store(0, Relaxed);
            OFF_CNT[i].store(0, Relaxed);
        }
        for c in self.by_id.iter().chain(self.hist.iter()) {
            c.store(0, Relaxed);
        }
        self.last_qpc.store(0, Relaxed);
        self.last_mon.store(current_monitor(), Relaxed);
        self.changes.lock().unwrap().clear();
        self.all.lock().unwrap().clear();
        self.log_all.store(false, Relaxed);
    }

    /// What the real callback would do for one counting event.
    fn on_event(&self, event_time_ms: Option<u32>) {
        let now = qpc();
        self.events.fetch_add(1, Relaxed);
        let last = self.last_qpc.swap(now, Relaxed);
        if last != 0 {
            self.hist[bucket(ticks_to_us(now - last))].fetch_add(1, Relaxed);
        }
        if let Some(t) = event_time_ms {
            let lag = unsafe { GetTickCount() }.wrapping_sub(t) as u64;
            if lag < 10_000 {
                self.lag_sum_ms.fetch_add(lag, Relaxed);
                self.lag_max_ms.fetch_max(lag, Relaxed);
            }
        }
        let mon = current_monitor();
        if self.log_all.load(Relaxed) {
            self.all.lock().unwrap().push((now, mon));
        }
        if mon != self.last_mon.swap(mon, Relaxed) {
            self.changes.lock().unwrap().push((now, mon));
        }
    }
}

/// Which windows raise the other location changes (diagnostic): open-addressed table, lock-free.
const SLOTS: usize = 256;
#[allow(clippy::declare_interior_mutable_const)]
const ZI: AtomicIsize = AtomicIsize::new(0);
static OFF_KEY: [AtomicIsize; SLOTS] = [ZI; SLOTS];
static OFF_CNT: [AtomicU64; SLOTS] = [Z; SLOTS];

fn note_window(h: isize) {
    let mut i = (h as usize >> 3).wrapping_mul(2654435761) % SLOTS;
    for _ in 0..16 {
        match OFF_KEY[i].compare_exchange(0, h, Relaxed, Relaxed) {
            Ok(_) => break,
            Err(k) if k == h => break,
            Err(_) => i = (i + 1) % SLOTS,
        }
    }
    OFF_CNT[i].fetch_add(1, Relaxed);
}

fn top_offenders() -> String {
    let mut v: Vec<(u64, isize)> = (0..SLOTS)
        .filter(|&i| OFF_CNT[i].load(Relaxed) > 0)
        .map(|i| (OFF_CNT[i].load(Relaxed), OFF_KEY[i].load(Relaxed)))
        .collect();
    v.sort_by(|a, b| b.cmp(a));
    v.iter()
        .take(5)
        .map(|(c, h)| {
            let mut buf = [0u16; 64];
            let n = unsafe { GetClassNameW(HWND(*h as *mut _), &mut buf) } as usize;
            format!("{c}x {:#x} \"{}\"", h, String::from_utf16_lossy(&buf[..n]))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

static HOOK: Source = Source::new("hook");
static RAW: Source = Source::new("raw");

fn qpc() -> i64 {
    let mut v = 0i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut v);
    }
    v
}

fn qpf() -> i64 {
    static F: AtomicI64 = AtomicI64::new(0);
    let f = F.load(Relaxed);
    if f != 0 {
        return f;
    }
    let mut v = 0i64;
    unsafe {
        let _ = QueryPerformanceFrequency(&mut v);
    }
    F.store(v, Relaxed);
    v
}

fn ticks_to_us(t: i64) -> u64 {
    (t.max(0) as u128 * 1_000_000 / qpf() as u128) as u64
}

fn us_f(t: i64) -> f64 {
    t as f64 * 1_000_000.0 / qpf() as f64
}

fn bucket(us: u64) -> usize {
    BUCKETS_US.iter().position(|&b| us < b).unwrap_or(BUCKETS_US.len())
}

fn current_monitor() -> isize {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST).0 as isize
    }
}

fn thread_cycles() -> u64 {
    let mut c = 0u64;
    unsafe {
        let _ = QueryThreadCycleTime(GetCurrentThread(), &mut c);
    }
    c
}

/// Cycles per second of a busy thread, to turn cycle counts into a percentage of one core.
fn cycles_per_second() -> f64 {
    let c0 = thread_cycles();
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(100) {
        std::hint::spin_loop();
    }
    (thread_cycles() - c0) as f64 / t0.elapsed().as_secs_f64()
}

// ---------------------------------------------------------------------------------------------------------
// Source threads.

unsafe extern "system" fn hook_proc(
    _h: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    event_time: u32,
) {
    let idx = if (-14..=0).contains(&id_object) { (-id_object) as usize } else { 15 };
    HOOK.by_id[idx].fetch_add(1, Relaxed);
    if id_object != OBJID_CURSOR {
        HOOK.other.fetch_add(1, Relaxed);
        note_window(_hwnd.0 as isize);
        return;
    }
    HOOK.on_event(Some(event_time));
}

unsafe extern "system" fn raw_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_INPUT {
        RAW.on_event(None);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

struct Running {
    tid: u32,
    join: thread::JoinHandle<()>,
}

fn spawn(src: &'static Source) -> Result<Running, String> {
    let (tx, rx) = mpsc::channel::<Result<u32, String>>();
    let is_hook = src.name == "hook";
    let join = thread::spawn(move || unsafe {
        let cleanup: Box<dyn FnOnce()> = if is_hook {
            let h = SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(hook_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            if h.0.is_null() {
                let _ = tx.send(Err("SetWinEventHook failed".into()));
                return;
            }
            Box::new(move || {
                let _ = UnhookWinEvent(h);
            })
        } else {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let class = w!("cursor_probe_raw");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(raw_wndproc),
                hInstance: hinst.into(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassW(&wc);
            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!("cursor_probe_raw"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinst.into()),
                None,
            ) {
                Ok(h) => h,
                Err(e) => {
                    let _ = tx.send(Err(format!("CreateWindowExW: {e}")));
                    return;
                }
            };
            let rid = RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x02,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            };
            if let Err(e) = RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32) {
                let _ = tx.send(Err(format!("RegisterRawInputDevices: {e}")));
                let _ = DestroyWindow(hwnd);
                return;
            }
            Box::new(move || {
                let _ = DestroyWindow(hwnd);
            })
        };
        let _ = tx.send(Ok(GetCurrentThreadId()));
        let base = thread_cycles();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        src.cycles.store(thread_cycles() - base, Relaxed);
        cleanup();
    });
    match rx.recv() {
        Ok(Ok(tid)) => Ok(Running { tid, join }),
        Ok(Err(e)) => Err(format!("{}: {e}", src.name)),
        Err(_) => Err(format!("{}: thread died", src.name)),
    }
}

fn stop(r: Running) {
    unsafe {
        let _ = PostThreadMessageW(r.tid, WM_QUIT, WPARAM(0), LPARAM(0));
    }
    let _ = r.join.join();
}

// ---------------------------------------------------------------------------------------------------------
// Monitors.

fn monitors() -> Vec<(isize, RECT)> {
    unsafe extern "system" fn cb(m: HMONITOR, _dc: HDC, r: *mut RECT, data: LPARAM) -> windows::core::BOOL {
        let v = &mut *(data.0 as *mut Vec<(isize, RECT)>);
        v.push((m.0 as isize, *r));
        true.into()
    }
    let mut v: Vec<(isize, RECT)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

/// A shared vertical edge: (left monitor, right monitor, edge x, a y inside both).
fn find_edge(m: &[(isize, RECT)]) -> Option<(isize, isize, i32, i32)> {
    for a in m {
        for b in m {
            if a.1.right == b.1.left {
                let top = a.1.top.max(b.1.top);
                let bottom = a.1.bottom.min(b.1.bottom);
                if bottom - top >= 100 {
                    return Some((a.0, b.0, a.1.right, (top + bottom) / 2));
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------------------
// Reports.

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v
}

fn hist_line(s: &Source) -> String {
    let labels = ["<0.5", "<1", "<1.5", "<2.5", "<5", "<20", ">=20"];
    labels
        .iter()
        .zip(s.hist.iter())
        .map(|(l, c)| format!("{l}ms:{}", c.load(Relaxed)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn by_id_line(s: &Source) -> String {
    let names = [
        "window", "sysmenu", "titlebar", "menu", "client", "vscroll", "hscroll", "sizegrip", "caret", "cursor",
        "alert", "sound", "queue", "pointer", "normal", "other",
    ];
    let v: Vec<String> = s
        .by_id
        .iter()
        .zip(names)
        .filter(|(c, _)| c.load(Relaxed) > 0)
        .map(|(c, n)| format!("{n}={}", c.load(Relaxed)))
        .collect();
    if v.is_empty() { "none".into() } else { v.join(" ") }
}

fn cpu_line(s: &Source, secs: f64, cps: f64) -> String {
    let cycles = s.cycles.load(Relaxed) as f64;
    let wake = s.events.load(Relaxed) + s.other.load(Relaxed);
    let per_wake = cycles / (wake.max(1) as f64);
    format!(
        "{:>4}: cycles {:.0} = {:.4} % of one core over {:.1}s; {:.0} cycles per wake-up ({wake} wake-ups); \
         1000 wake-ups/s would cost ~ {:.2} % of one core",
        s.name,
        cycles,
        cycles / (cps * secs) * 100.0,
        secs,
        per_wake,
        per_wake * 1000.0 / cps * 100.0,
    )
}

fn watch(secs: u64, which: &str, quiet: bool) -> Result<(), String> {
    let use_hook = which != "raw";
    let use_raw = which != "hook";
    let cps = cycles_per_second();
    let start_pos = cursor();
    HOOK.reset();
    RAW.reset();
    let h = if use_hook { Some(spawn(&HOOK)?) } else { None };
    let r = if use_raw { Some(spawn(&RAW)?) } else { None };
    println!("watching {secs} s, source {which}; the mouse is yours (idle test: do not touch it)");
    let t0 = Instant::now();
    let mut prev = (0u64, 0u64, 0u64);
    let mut per_sec: Vec<(u64, u64)> = Vec::new();
    for i in 1..=secs {
        thread::sleep((t0 + Duration::from_secs(i)).saturating_duration_since(Instant::now()));
        let cur = (HOOK.events.load(Relaxed), HOOK.other.load(Relaxed), RAW.events.load(Relaxed));
        if !quiet {
            println!("t={i:>3}s hook cursor={:>5} other={:>4} | raw={:>5}", cur.0 - prev.0, cur.1 - prev.1, cur.2 - prev.2);
        }
        per_sec.push((cur.0 - prev.0, cur.2 - prev.2));
        prev = cur;
    }
    let secs_f = t0.elapsed().as_secs_f64();
    if let Some(h) = h {
        stop(h);
    }
    if let Some(r) = r {
        stop(r);
    }
    let end_pos = cursor();
    println!("\n== summary ({secs_f:.1} s) ==");
    println!("cursor at start {start_pos:?}, at end {end_pos:?}");
    for (s, on) in [(&HOOK, use_hook), (&RAW, use_raw)] {
        if !on {
            continue;
        }
        let n = s.events.load(Relaxed);
        let idx = if s.name == "hook" { 0 } else { 1 };
        let max = per_sec.iter().map(|p| if idx == 0 { p.0 } else { p.1 }).max().unwrap_or(0);
        println!("{:>4}: counting events {n} ({:.1}/s mean, {max}/s max), monitor changes {}", s.name, n as f64 / secs_f, s.changes.lock().unwrap().len());
        println!("      intervals {}", hist_line(s));
        if s.name == "hook" {
            let e = n.max(1);
            println!(
                "      other location changes {} ({:.1}/s); by idObject: {}; lag (tick clock, 15 ms steps) mean {:.1} ms max {} ms",
                s.other.load(Relaxed),
                s.other.load(Relaxed) as f64 / secs_f,
                by_id_line(s),
                s.lag_sum_ms.load(Relaxed) as f64 / e as f64,
                s.lag_max_ms.load(Relaxed),
            );
        }
    }
    for (s, on) in [(&HOOK, use_hook), (&RAW, use_raw)] {
        if on {
            println!("{}", cpu_line(s, secs_f, cps));
        }
    }
    if use_hook {
        println!("hook top windows behind the other location changes: {}", top_offenders());
    }
    if use_hook && use_raw {
        let hc = HOOK.changes.lock().unwrap().clone();
        let rc = RAW.changes.lock().unwrap().clone();
        let mut d = Vec::new();
        for (t, m) in &hc {
            if let Some((rt, _)) = rc.iter().filter(|(rt, rm)| rm == m && (rt - t).abs() < qpf() / 2).min_by_key(|(rt, _)| (rt - t).abs()) {
                d.push(us_f(t - rt) / 1000.0);
            }
        }
        let d = sorted(d);
        println!(
            "monitor changes: hook {} raw {}; paired {}; hook minus raw (ms) p50 {:.2} min {:.2} max {:.2}",
            hc.len(),
            rc.len(),
            d.len(),
            percentile(&d, 0.5),
            percentile(&d, 0.0),
            percentile(&d, 1.0),
        );
    }
    Ok(())
}

fn cursor() -> (i32, i32) {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

// ---------------------------------------------------------------------------------------------------------
// Scripted crossing test.

struct Cross {
    phase: &'static str,
    t_send: i64,
    target: isize,
}

fn send_abs(x: i32, y: i32) {
    let (vx, vy, vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    let nx = ((x - vx) as i64 * 65535 + (vw as i64 - 1) / 2) / (vw as i64 - 1);
    let ny = ((y - vy) as i64 * 65535 + (vh as i64 - 1) / 2) / (vh as i64 - 1);
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: nx as i32,
                dy: ny as i32,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        SendInput(&[input], size_of::<INPUT>() as i32);
    }
}

fn snapshot() -> (u64, u64, u64) {
    (HOOK.events.load(Relaxed), HOOK.other.load(Relaxed), RAW.events.load(Relaxed))
}

fn scripted() -> Result<(), String> {
    let mons = monitors();
    println!("monitors: {:?}", mons.iter().map(|(_, r)| (r.left, r.top, r.right, r.bottom)).collect::<Vec<_>>());
    let (a, b, ex, y) = find_edge(&mons).ok_or("no two monitors share a vertical edge; scripted test needs one")?;
    let saved = cursor();
    println!("ANNOUNCEMENT: in 2 s the mouse pointer moves by itself across x={ex} (y={y}) for about 2 s, then returns to {saved:?}.");
    thread::sleep(Duration::from_secs(2));
    let cps = cycles_per_second();

    unsafe {
        let _ = SetCursorPos(ex - 200, y);
    }
    thread::sleep(Duration::from_millis(150));
    HOOK.reset();
    RAW.reset();
    let h = spawn(&HOOK)?;
    let r = spawn(&RAW)?;
    thread::sleep(Duration::from_millis(100));
    let t_start = Instant::now();
    let t_start_q = qpc();

    let mut crosses: Vec<Cross> = Vec::new();
    type Counts = (u64, u64, u64);
    let mut phase_counts: Vec<(&'static str, Counts, Counts, usize)> = Vec::new();

    HOOK.log_all.store(true, Relaxed);
    RAW.log_all.store(true, Relaxed);
    // Phase 1: SendInput, 4 px absolute steps over the edge, 8 ms apart; 4 passes.
    let snap0 = snapshot();
    let mut steps = 0usize;
    for pass in 0..4 {
        let target = if pass % 2 == 0 { b } else { a };
        let xs: Vec<i32> = (-4..=4).map(|i| ex + i * 4).collect();
        let xs: Vec<i32> = if target == b { xs } else { xs.into_iter().rev().collect() };
        let mut prev_mon = current_monitor();
        let mut done = false;
        for x in xs {
            let t = qpc();
            send_abs(x, y);
            steps += 1;
            thread::sleep(Duration::from_millis(8));
            let m = current_monitor();
            if !done && m != prev_mon && m == target {
                crosses.push(Cross { phase: "SendInput", t_send: t, target });
                done = true;
            }
            prev_mon = m;
        }
    }
    phase_counts.push(("SendInput", snap0, snapshot(), steps));

    // Phase 2: SetCursorPos jumps over the edge, 300 ms apart (slower than the event latency seen in a first run
    // with 70 ms: callbacks read the cursor later and saw the next jump); 4 jumps.
    let snap1 = snapshot();
    let mut mismatch = 0;
    for i in 0..4 {
        let (x, target) = if i % 2 == 0 { (ex + 200, b) } else { (ex - 200, a) };
        let t = qpc();
        unsafe {
            let _ = SetCursorPos(x, y);
        }
        if cursor() != (x, y) {
            mismatch += 1;
        }
        crosses.push(Cross { phase: "SetCursorPos", t_send: t, target });
        thread::sleep(Duration::from_millis(300));
        if t_start.elapsed() > Duration::from_millis(2600) {
            break;
        }
    }
    phase_counts.push(("SetCursorPos cross", snap1, snapshot(), 4));

    // Phase 3: SetCursorPos inside one monitor, 3 small jumps.
    let snap2 = snapshot();
    for i in 0..3 {
        unsafe {
            let _ = SetCursorPos(ex + 100 + i * 20, y);
        }
        thread::sleep(Duration::from_millis(100));
    }
    phase_counts.push(("SetCursorPos same monitor", snap2, snapshot(), 3));
    thread::sleep(Duration::from_millis(100));
    let moved_for = t_start.elapsed();
    stop(h);
    stop(r);
    unsafe {
        let _ = SetCursorPos(saved.0, saved.1);
    }
    println!("pointer moved for {:.2} s, restored to {:?} (now {:?})", moved_for.as_secs_f64(), saved, cursor());
    println!("SetCursorPos: GetCursorPos right after the call differed from the request {mismatch} times of 4");

    println!("\n== events per phase (hook cursor / hook other / raw) ==");
    for (name, s0, s1, n) in &phase_counts {
        println!(
            "{name:<26} {n:>3} moves: hook cursor {:>3}, hook other {:>3}, raw {:>3}",
            s1.0 - s0.0,
            s1.1 - s0.1,
            s1.2 - s0.2
        );
    }

    println!("\n== crossing delay: send -> first event whose callback sees the new monitor (us) ==");
    for phase in ["SendInput", "SetCursorPos"] {
        for (s, label) in [(&HOOK, "hook"), (&RAW, "raw")] {
            let ch = s.changes.lock().unwrap().clone();
            let mut d = Vec::new();
            let mut missed = 0;
            let mut n = 0;
            for c in crosses.iter().filter(|c| c.phase == phase) {
                n += 1;
                match ch.iter().find(|(t, m)| *t >= c.t_send && *m == c.target && *t - c.t_send < qpf() / 3) {
                    Some((t, _)) => d.push(us_f(t - c.t_send)),
                    None => missed += 1,
                }
            }
            let d = sorted(d);
            println!(
                "{phase:<13} {label:>4}: crossings {n}, seen {}, missed {missed}; p50 {:.0} us, max {:.0} us, min {:.0} us",
                d.len(),
                percentile(&d, 0.5),
                percentile(&d, 1.0),
                percentile(&d, 0.0),
            );
        }
    }
    let _ = t_start_q;

    println!("\n== SetCursorPos: first event of any kind after each call (us; monitor the callback saw) ==");
    for (s, label) in [(&HOOK, "hook"), (&RAW, "raw")] {
        let all = s.all.lock().unwrap().clone();
        for c in crosses.iter().filter(|c| c.phase == "SetCursorPos") {
            match all.iter().find(|(t, _)| *t >= c.t_send) {
                Some((t, m)) => println!("{label:>4}: {:>8.0} us, saw target monitor: {}", us_f(t - c.t_send), *m == c.target),
                None => println!("{label:>4}: no event"),
            }
        }
    }
    println!("\n== cost ==");
    println!("{}", cpu_line(&HOOK, moved_for.as_secs_f64(), cps));
    println!("{}", cpu_line(&RAW, moved_for.as_secs_f64(), cps));
    println!("hook other location changes by idObject: {}", by_id_line(&HOOK));
    println!("hook top windows behind them: {}", top_offenders());
    Ok(())
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |n: &str| args.iter().any(|a| a == n);
    let value = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned();
    let res = if flag("--scripted") {
        scripted()
    } else if let Some(n) = value("--watch") {
        let secs: u64 = n.parse().unwrap_or(10);
        let which = value("--source").unwrap_or_else(|| "both".into());
        watch(secs, &which, flag("--quiet"))
    } else {
        println!("usage: cursor-probe --watch N [--source hook|raw|both] [--quiet] | --scripted");
        Ok(())
    };
    if let Err(e) = res {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rt: i32, b: i32) -> RECT {
        RECT { left: l, top: t, right: rt, bottom: b }
    }

    #[test]
    fn bucket_bounds() {
        assert_eq!(bucket(0), 0);
        assert_eq!(bucket(499), 0);
        assert_eq!(bucket(500), 1);
        assert_eq!(bucket(19_999), 5);
        assert_eq!(bucket(20_000), 6);
    }

    #[test]
    fn edge_between_adjacent_monitors() {
        let m = [(1, r(0, 0, 2560, 1440)), (2, r(-2560, 0, 0, 1440))];
        assert_eq!(find_edge(&m), Some((2, 1, 0, 720)));
    }

    #[test]
    fn no_edge_when_stacked_or_barely_touching() {
        assert_eq!(find_edge(&[(1, r(0, 0, 100, 100)), (2, r(0, 100, 100, 200))]), None);
        assert_eq!(find_edge(&[(1, r(0, 0, 100, 100)), (2, r(100, 90, 200, 190))]), None);
    }

    #[test]
    fn percentile_picks_ranks() {
        let v = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(percentile(&v, 0.0), 1.0);
        assert_eq!(percentile(&v, 0.5), 3.0);
        assert_eq!(percentile(&v, 1.0), 5.0);
        assert!(percentile(&[], 0.5).is_nan());
    }
}
