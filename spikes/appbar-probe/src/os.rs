//! Thin Win32 wrappers for the probe. The probe is single-threaded except for the sampler.

use crate::calc::{strip, Edge, Rect, State};
use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, GetSysColorBrush, COLOR_HIGHLIGHT, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetAwarenessFromDpiAwarenessContext, GetDpiForMonitor, GetDpiForWindow, GetThreadDpiAwarenessContext,
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    DPI_AWARENESS_CONTEXT_SYSTEM_AWARE, DPI_AWARENESS_CONTEXT_UNAWARE, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_BOTTOM, ABE_TOP, ABM_GETAUTOHIDEBAREX, ABM_GETSTATE, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE,
    ABM_SETAUTOHIDEBAREX, ABM_SETPOS, ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, GetClassNameW, GetForegroundWindow,
    GetWindowRect, GetWindowThreadProcessId, IsWindow, IsWindowVisible, IsZoomed, MsgWaitForMultipleObjects,
    PeekMessageW, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetLayeredWindowAttributes, SetWindowPos,
    ShowWindow, TranslateMessage, HWND_TOPMOST, LWA_ALPHA, MSG, PM_REMOVE, QS_ALLINPUT, SPI_SETWORKAREA,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_SHOWMAXIMIZED, SW_SHOWNOACTIVATE, WM_APP, WM_DISPLAYCHANGE, WM_SETTINGCHANGE,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_OVERLAPPEDWINDOW,
    WS_POPUP,
};

pub const CB_MSG: u32 = WM_APP + 1;
static TB_CREATED: AtomicU32 = AtomicU32::new(0);

pub fn rc(r: Rect) -> RECT {
    RECT { left: r.l, top: r.t, right: r.r, bottom: r.b }
}
pub fn rect(r: RECT) -> Rect {
    Rect::new(r.left, r.top, r.right, r.bottom)
}
pub fn hwnd_of(v: usize) -> HWND {
    HWND(v as *mut c_void)
}
pub fn val(h: HWND) -> usize {
    h.0 as usize
}

// ---------------------------------------------------------------- DPI

pub fn set_dpi(mode: &str) {
    let ctx = match mode {
        "unaware" => DPI_AWARENESS_CONTEXT_UNAWARE,
        "system" => DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
        _ => DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    // SAFETY: plain call; fails (ignored) if the awareness was already set.
    let _ = unsafe { SetProcessDpiAwarenessContext(ctx) };
}

pub fn dpi_awareness_name() -> String {
    // SAFETY: plain queries.
    let ctx: DPI_AWARENESS_CONTEXT = unsafe { GetThreadDpiAwarenessContext() };
    let a = unsafe { GetAwarenessFromDpiAwarenessContext(ctx) };
    format!("{a:?}")
}

// ---------------------------------------------------------------- monitors, windows

#[derive(Clone, Debug)]
pub struct Monitor {
    pub name: String,
    pub hmon: isize,
    pub rc: Rect,
    pub work: Rect,
    pub primary: bool,
    pub dpi: u32,
}

fn read_monitor(h: HMONITOR) -> Option<Monitor> {
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `mi` is a MONITORINFOEXW whose cbSize is set; the pointer is valid for the call.
    if !unsafe { GetMonitorInfoW(h, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO) }.as_bool() {
        return None;
    }
    let len = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(mi.szDevice.len());
    let (mut dx, mut dy) = (96u32, 96u32);
    // SAFETY: out pointers are valid locals.
    let _ = unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
    Some(Monitor {
        name: String::from_utf16_lossy(&mi.szDevice[..len]),
        hmon: h.0 as isize,
        rc: rect(mi.monitorInfo.rcMonitor),
        work: rect(mi.monitorInfo.rcWork),
        primary: mi.monitorInfo.dwFlags & 1 != 0,
        dpi: dx,
    })
}

/// Monitors sorted by device name (`\\.\DISPLAY1` first).
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn cb(h: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        // SAFETY: `l` is the address of the Vec passed below.
        let v = unsafe { &mut *(l.0 as *mut Vec<isize>) };
        v.push(h.0 as isize);
        BOOL(1)
    }
    let mut hs: Vec<isize> = Vec::new();
    // SAFETY: the callback only pushes into `hs`, which outlives the call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut hs as *mut Vec<isize> as isize)) };
    let mut v: Vec<Monitor> = hs.into_iter().filter_map(|h| read_monitor(HMONITOR(h as *mut c_void))).collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

pub fn work_areas(mons: &[Monitor]) -> Vec<Rect> {
    mons.iter().map(|m| read_monitor(HMONITOR(m.hmon as *mut c_void)).map(|n| n.work).unwrap_or_default()).collect()
}

pub fn class_of(h: HWND) -> String {
    let mut b = [0u16; 128];
    // SAFETY: buffer is a valid slice.
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}

pub fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: out pointer is a valid local.
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

pub fn is_window(h: HWND) -> bool {
    // SAFETY: plain query.
    unsafe { IsWindow(Some(h)) }.as_bool()
}

pub fn frame(h: HWND) -> Rect {
    let mut r = RECT::default();
    // SAFETY: out pointer and size match DWMWA_EXTENDED_FRAME_BOUNDS (a RECT).
    let ok = unsafe {
        DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut RECT as *mut c_void, size_of::<RECT>() as u32)
    };
    if ok.is_ok() {
        return rect(r);
    }
    // SAFETY: out pointer is a valid local.
    if unsafe { GetWindowRect(h, &mut r) }.is_ok() { rect(r) } else { Rect::default() }
}

pub fn window_rect(h: HWND) -> Rect {
    let mut r = RECT::default();
    // SAFETY: out pointer is a valid local.
    if unsafe { GetWindowRect(h, &mut r) }.is_ok() { rect(r) } else { Rect::default() }
}

pub fn foreground() -> HWND {
    // SAFETY: plain query.
    unsafe { GetForegroundWindow() }
}

pub fn set_foreground(h: HWND) -> bool {
    // SAFETY: plain call.
    unsafe { SetForegroundWindow(h) }.as_bool()
}

pub fn is_visible(h: HWND) -> bool {
    // SAFETY: plain query.
    unsafe { IsWindowVisible(h) }.as_bool()
}

#[derive(Clone, Debug)]
pub struct Win {
    pub hwnd: usize,
    pub class: String,
    pub pid: u32,
    pub rect: Rect,
    pub visible: bool,
}

fn enum_windows(filter: impl Fn(HWND) -> bool) -> Vec<Win> {
    struct Ctx<'a> {
        out: Vec<Win>,
        filter: &'a dyn Fn(HWND) -> bool,
    }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        // SAFETY: `l` is the address of the Ctx below.
        let c = unsafe { &mut *(l.0 as *mut Ctx) };
        if (c.filter)(h) {
            c.out.push(Win { hwnd: val(h), class: class_of(h), pid: pid_of(h), rect: window_rect(h), visible: is_visible(h) });
        }
        BOOL(1)
    }
    let mut c = Ctx { out: Vec::new(), filter: &filter };
    // SAFETY: the callback only touches `c`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(cb), LPARAM(&mut c as *mut Ctx as isize)) };
    c.out
}

/// Explorer's taskbar windows (`Shell_TrayWnd`, `Shell_SecondaryTrayWnd`).
pub fn taskbars() -> Vec<Win> {
    enum_windows(|h| {
        let c = class_of(h);
        c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd"
    })
}

pub fn primary_taskbar() -> Option<HWND> {
    taskbars().into_iter().find(|w| w.class == "Shell_TrayWnd").map(|w| hwnd_of(w.hwnd))
}

fn is_cloaked(h: HWND) -> bool {
    let mut v = 0u32;
    // SAFETY: out pointer and size match DWMWA_CLOAKED (a DWORD).
    let ok = unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut v as *mut u32 as *mut c_void, 4) };
    ok.is_ok() && v != 0
}

/// Visible, maximised, uncloaked top-level windows of other processes (read-only: used to see what real apps do).
pub fn foreign_maximised() -> Vec<Win> {
    let me = std::process::id();
    enum_windows(move |h| {
        // SAFETY: plain queries.
        is_visible(h) && unsafe { IsZoomed(h) }.as_bool() && pid_of(h) != me && !is_cloaked(h)
    })
}

// ---------------------------------------------------------------- app-bar messages

fn bar_msg(msg: u32, hwnd: HWND, edge: u32, r: Rect, lparam: isize, cb: u32) -> (usize, Rect) {
    let mut d = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: cb,
        uEdge: edge,
        rc: rc(r),
        lParam: LPARAM(lparam),
    };
    // SAFETY: `d` outlives the call and cbSize is set.
    let res = unsafe { SHAppBarMessage(msg, &mut d) };
    (res, rect(d.rc))
}

pub fn abe(e: Edge) -> u32 {
    match e {
        Edge::Top => ABE_TOP,
        Edge::Bottom => ABE_BOTTOM,
    }
}

pub fn ab_new(h: HWND) -> (bool, Duration) {
    let t = Instant::now();
    let (r, _) = bar_msg(ABM_NEW, h, 0, Rect::default(), 0, CB_MSG);
    (r != 0, t.elapsed())
}
pub fn ab_remove(h: HWND) -> (bool, Duration) {
    let t = Instant::now();
    let (r, _) = bar_msg(ABM_REMOVE, h, 0, Rect::default(), 0, 0);
    (r != 0, t.elapsed())
}
pub fn ab_query(h: HWND, e: Edge, r: Rect) -> (Rect, Duration) {
    let t = Instant::now();
    let (_, out) = bar_msg(ABM_QUERYPOS, h, abe(e), r, 0, 0);
    (out, t.elapsed())
}
pub fn ab_set(h: HWND, e: Edge, r: Rect) -> (Rect, Duration) {
    let t = Instant::now();
    let (_, out) = bar_msg(ABM_SETPOS, h, abe(e), r, 0, 0);
    (out, t.elapsed())
}
/// `ABM_SETAUTOHIDEBAREX`: `mon` is the monitor rectangle. Returns the API result.
pub fn ab_set_autohide(h: HWND, e: Edge, mon: Rect, on: bool) -> bool {
    bar_msg(ABM_SETAUTOHIDEBAREX, h, abe(e), mon, on as isize, 0).0 != 0
}
/// `ABM_GETAUTOHIDEBAREX`: the HWND registered as the autohide bar on that edge of that monitor.
pub fn ab_get_autohide(e: Edge, mon: Rect) -> Option<HWND> {
    let v = bar_msg(ABM_GETAUTOHIDEBAREX, HWND::default(), abe(e), mon, 0, 0).0;
    (v != 0).then(|| hwnd_of(v))
}
/// `ABM_GETSTATE` (bit 0 = auto-hide).
pub fn ab_state() -> usize {
    bar_msg(ABM_GETSTATE, HWND::default(), 0, Rect::default(), 0, 0).0
}
pub fn taskbar_autohide() -> bool {
    ab_state() & ABS_AUTOHIDE as usize != 0
}
/// `ABM_SETSTATE` on the primary taskbar, as `dbb-taskbar` does it.
pub fn set_taskbar_autohide(on: bool) {
    if let Some(tb) = primary_taskbar() {
        let flags = ABS_ALWAYSONTOP | if on { ABS_AUTOHIDE } else { 0 };
        bar_msg(ABM_SETSTATE, tb, 0, Rect::default(), flags as isize, 0);
    }
}

/// Result of registering and placing one bar.
#[derive(Debug)]
pub struct Placed {
    pub new_ok: Option<bool>,
    pub query_in: Rect,
    pub query_out: Rect,
    pub strip: Rect,
    pub set_out: Rect,
    pub t_new: Duration,
    pub t_query: Duration,
    pub t_set: Duration,
}

// ---------------------------------------------------------------- bar windows

thread_local! {
    static EVENTS: RefCell<Vec<(Instant, String)>> = const { RefCell::new(Vec::new()) };
    static LABELS: RefCell<Vec<(usize, String)>> = const { RefCell::new(Vec::new()) };
}

fn label_of(h: HWND) -> String {
    LABELS.with(|l| l.borrow().iter().find(|(v, _)| *v == val(h)).map(|(_, s)| s.clone()).unwrap_or_default())
}

fn push_event(text: String) {
    EVENTS.with(|e| e.borrow_mut().push((Instant::now(), text)));
}

pub fn drain_events() -> Vec<(Instant, String)> {
    EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut()))
}

pub fn print_events(origin: Instant, evs: &[(Instant, String)], indent: &str) {
    if evs.is_empty() {
        println!("{indent}events: none");
    }
    for (t, s) in evs {
        println!("{indent}+{:>7.1} ms  {s}", t.saturating_duration_since(origin).as_secs_f64() * 1000.0);
    }
}

fn abn_name(code: usize) -> &'static str {
    match code {
        0 => "ABN_STATECHANGE",
        1 => "ABN_POSCHANGED",
        2 => "ABN_FULLSCREENAPP",
        3 => "ABN_WINDOWARRANGE",
        _ => "ABN_?",
    }
}

unsafe extern "system" fn bar_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let tb = TB_CREATED.load(Ordering::Relaxed);
    if msg == CB_MSG {
        push_event(format!("[{}] {} lParam={}", label_of(h), abn_name(wp.0), lp.0));
    } else if msg == WM_SETTINGCHANGE && wp.0 as u32 == SPI_SETWORKAREA.0 {
        push_event(format!("[{}] WM_SETTINGCHANGE SPI_SETWORKAREA", label_of(h)));
    } else if msg == WM_DISPLAYCHANGE {
        push_event(format!("[{}] WM_DISPLAYCHANGE", label_of(h)));
    } else if tb != 0 && msg == tb {
        push_event(format!("[{}] TaskbarCreated", label_of(h)));
    }
    // SAFETY: forwarding the unhandled message with the original arguments.
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

const CLASS: PCWSTR = w!("appbar-probe.window");

fn ensure_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: registers one window class for this process; every pointer is static or a local that outlives the call.
        unsafe {
            TB_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
            let hi = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(bar_proc),
                hInstance: hi.into(),
                lpszClassName: CLASS,
                hbrBackground: GetSysColorBrush(COLOR_HIGHLIGHT),
                ..Default::default()
            };
            RegisterClassW(&wc);
        }
    });
}

fn create(label: &str, ex: windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE, style: windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE, r: Rect, alpha: u8) -> HWND {
    ensure_class();
    // SAFETY: class registered above; all arguments are plain values.
    let h = unsafe {
        let hi = GetModuleHandleW(None).unwrap_or_default();
        CreateWindowExW(ex | WS_EX_LAYERED, CLASS, w!("appbar-probe"), style, r.l, r.t, r.w(), r.h(), None, None, Some(hi.into()), None)
            .expect("CreateWindowExW")
    };
    // SAFETY: valid layered window.
    let _ = unsafe { SetLayeredWindowAttributes(h, COLORREF(0), alpha, LWA_ALPHA) };
    LABELS.with(|l| l.borrow_mut().push((val(h), label.to_string())));
    h
}

/// A non-activating, click-through, semi-transparent popup (an app-bar window stand-in).
pub fn create_bar(label: &str) -> HWND {
    let h = create(
        label,
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT,
        WS_POPUP,
        Rect::new(0, 0, 100, 40),
        70,
    );
    // SAFETY: valid window.
    let _ = unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
    h
}

/// An almost invisible, click-through window maximised on `mon` (shows what a maximised app does).
pub fn create_maximised(label: &str, mon: &Monitor) -> HWND {
    let h = create(
        label,
        WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
        WS_OVERLAPPEDWINDOW,
        Rect::new(mon.rc.l + 200, mon.rc.t + 200, mon.rc.l + 1000, mon.rc.t + 800),
        10,
    );
    // SAFETY: valid window.
    let _ = unsafe { ShowWindow(h, SW_SHOWMAXIMIZED) };
    h
}

/// A popup covering the whole monitor, nearly transparent, click-through.
pub fn create_fullscreen(label: &str, mon: &Monitor, activate: bool) -> HWND {
    let ex = WS_EX_TRANSPARENT | if activate { windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(0) } else { WS_EX_NOACTIVATE };
    let h = create(label, ex, WS_POPUP, mon.rc, 40);
    // SAFETY: valid window.
    let _ = unsafe { ShowWindow(h, if activate { windows::Win32::UI::WindowsAndMessaging::SW_SHOW } else { SW_SHOWNOACTIVATE }) };
    h
}

pub fn is_zoomed(h: HWND) -> bool {
    // SAFETY: plain query.
    unsafe { IsZoomed(h) }.as_bool()
}

pub fn place(h: HWND, r: Rect) {
    // SAFETY: valid window; flags keep it from activating.
    let _ = unsafe { SetWindowPos(h, Some(HWND_TOPMOST), r.l, r.t, r.w(), r.h(), SWP_NOACTIVATE | SWP_SHOWWINDOW) };
}

pub fn dpi_of_window(h: HWND) -> u32 {
    // SAFETY: plain query.
    unsafe { GetDpiForWindow(h) }
}

pub fn destroy(h: HWND) {
    // SAFETY: plain call; a stale handle just fails.
    let _ = unsafe { DestroyWindow(h) };
}

/// One app bar: window plus registration state. Dropping it removes the registration and the window.
pub struct Bar {
    pub hwnd: HWND,
    pub registered: bool,
}

impl Bar {
    pub fn new(label: &str) -> Self {
        Self { hwnd: create_bar(label), registered: false }
    }

    /// `[ABM_NEW]`, `ABM_QUERYPOS` for the monitor, cut to `size`, `ABM_SETPOS`, then move the window onto the strip.
    pub fn reserve(&mut self, edge: Edge, mon: Rect, size: i32, new: bool) -> Placed {
        let t_new_start = Instant::now();
        let new_ok = new.then(|| ab_new(self.hwnd).0);
        let t_new = t_new_start.elapsed();
        if new {
            self.registered = true;
        }
        let (q, t_query) = ab_query(self.hwnd, edge, mon);
        let s = strip(q, edge, size);
        let (set_out, t_set) = ab_set(self.hwnd, edge, s);
        place(self.hwnd, set_out);
        Placed { new_ok, query_in: mon, query_out: q, strip: s, set_out, t_new, t_query, t_set }
    }

    pub fn remove(&mut self) -> Duration {
        let d = ab_remove(self.hwnd).1;
        self.registered = false;
        d
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        if self.registered {
            ab_remove(self.hwnd);
        }
        destroy(self.hwnd);
    }
}

// ---------------------------------------------------------------- message pump, sampler

pub fn pump_once() {
    let mut m = MSG::default();
    // SAFETY: standard message pump on the calling thread.
    unsafe {
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

/// Pump messages for `d` without spinning.
pub fn pump_for(d: Duration) {
    let end = Instant::now() + d;
    loop {
        pump_once();
        let now = Instant::now();
        if now >= end {
            return;
        }
        let ms = (end - now).as_millis().clamp(1, 50) as u32;
        // SAFETY: no handles, wake on any input/message.
        unsafe { MsgWaitForMultipleObjects(None, false, ms, QS_ALLINPUT) };
    }
}

/// Polls the work area of every monitor and the frame of tracked windows on a worker thread and keeps every change.
/// The main thread can then call synchronous app-bar messages and still see when things changed during the call.
pub struct Sampler {
    stop: Arc<AtomicBool>,
    out: Arc<Mutex<Vec<State>>>,
    join: Option<std::thread::JoinHandle<()>>,
    pub t0: Instant,
    pub cols: Vec<String>,
}

impl Sampler {
    /// Columns: the work area of each monitor, then each tracked window's frame.
    pub fn start(mons: &[Monitor], tracked: &[(String, usize)]) -> Self {
        let t0 = Instant::now();
        let stop = Arc::new(AtomicBool::new(false));
        let out = Arc::new(Mutex::new(Vec::<State>::new()));
        let mut cols: Vec<String> = mons.iter().map(|m| format!("work {}", m.name)).collect();
        cols.extend(tracked.iter().map(|(l, _)| l.clone()));
        let hm: Vec<isize> = mons.iter().map(|m| m.hmon).collect();
        let hw: Vec<usize> = tracked.iter().map(|(_, h)| *h).collect();
        let (s2, o2) = (stop.clone(), out.clone());
        let join = std::thread::spawn(move || {
            let snap = || -> Vec<Rect> {
                let mut v: Vec<Rect> =
                    hm.iter().map(|&h| read_monitor(HMONITOR(h as *mut c_void)).map(|m| m.work).unwrap_or_default()).collect();
                v.extend(hw.iter().map(|&h| frame(hwnd_of(h))));
                v
            };
            let mut last: Vec<Rect> = Vec::new();
            while !s2.load(Ordering::Relaxed) {
                let cur = snap();
                if cur != last {
                    o2.lock().unwrap().push((t0.elapsed().as_secs_f64() * 1000.0, cur.clone()));
                    last = cur;
                }
                std::thread::sleep(Duration::from_micros(300));
            }
        });
        // Wait for the first reading so `states[0]` is the initial state.
        while out.lock().unwrap().is_empty() {
            std::thread::sleep(Duration::from_millis(1));
        }
        Self { stop, out, join: Some(join), t0, cols }
    }

    /// Milliseconds since the sampler started.
    pub fn now_ms(&self) -> f64 {
        self.t0.elapsed().as_secs_f64() * 1000.0
    }

    pub fn stop(mut self) -> Vec<State> {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        let v = self.out.lock().unwrap().clone();
        v
    }
}

/// Text form of the changes after `origin_ms`, one line per change, columns that moved only.
pub fn print_timeline(cols: &[String], states: &[State], origin_ms: f64, indent: &str) {
    for pair in states.windows(2) {
        let (p, c) = (&pair[0], &pair[1]);
        if c.0 < origin_ms {
            continue;
        }
        let mut parts = Vec::new();
        for (i, name) in cols.iter().enumerate() {
            if p.1.get(i) != c.1.get(i) {
                parts.push(format!("{name}: {} -> {}", p.1[i], c.1[i]));
            }
        }
        println!("{indent}+{:>7.1} ms  {}", c.0 - origin_ms, parts.join(" | "));
    }
}

/// A copy of the queued events, leaving them queued.
pub fn peek_events() -> Vec<(Instant, String)> {
    EVENTS.with(|e| e.borrow().clone())
}
