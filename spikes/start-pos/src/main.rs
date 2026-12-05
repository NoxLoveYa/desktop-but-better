//! Spike (docs/shell-design.md 6.4, "Start position and z-order"): where Windows 11 Start opens next to the dock,
//! whether another process can move its window, and where it sits in the z-order against a topmost window of ours.
//!
//! start-pos info
//! start-pos open [--reserve PX] [--ztest] [--move DY] [--shot PREFIX]
//!
//! `open` posts `SC_TASKLIST` to `Shell_TrayWnd` (what the shell does), waits for Start to become the foreground window
//! (`EVENT_SYSTEM_FOREGROUND`, no polling), logs geometry at a few times, optionally runs the z-order test (a magenta
//! topmost no-activate window over Start, `EnumWindows` order and one screen pixel), optionally moves the Start window
//! with `SetWindowPos` by DY pixels and watches whether it sticks, then closes Start with the same post (a toggle).
//! `--reserve PX` first registers a bottom app bar of PX pixels on the primary monitor (removed at the end).
//! No input is sent. The probe windows never activate.

use std::{cell::RefCell, ffi::c_void, mem::size_of, time::Instant};

use windows::{
    core::{w, BOOL, PCWSTR, PWSTR},
    Win32::{
        Foundation::{COLORREF, HANDLE, HMODULE, HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS},
            Gdi::{
                BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC, DeleteObject,
                EnumDisplayMonitors, GetDC, GetDIBits, GetMonitorInfoW, GetPixel, ReleaseDC, SelectObject, BITMAPINFO,
                BITMAPINFOHEADER, DIB_RGB_COLORS, HDC, HMONITOR, MONITORINFO, SRCCOPY,
            },
        },
        Security::{
            GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel, TokenIsAppContainer,
            TokenUIAccess, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            Threading::{
                OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            Shell::{
                SHAppBarMessage, ABE_BOTTOM, ABM_GETSTATE, ABM_GETTASKBARPOS, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE,
                ABM_SETPOS, APPBARDATA,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, FindWindowW, GetAncestor,
                GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowLongW, GetWindowRect,
                GetWindowThreadProcessId, IsWindowVisible, KillTimer, PostMessageW, PostQuitMessage, RegisterClassW,
                SetTimer, SetWindowPos, ShowWindow, TranslateMessage, GA_PARENT, GA_ROOT, GA_ROOTOWNER, GWL_EXSTYLE, HWND_TOPMOST, MSG,
                SC_TASKLIST, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WM_SYSCOMMAND, WM_TIMER,
                WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
            },
        },
    },
};

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const WINEVENT_OUTOFCONTEXT: u32 = 0;

#[derive(Clone, Debug)]
enum Act {
    Open,
    Snap(&'static str),
    ZStart,
    Reassert,
    ZEnd,
    Move(i32),
    Shot(&'static str),
    Close,
    Quit,
    Timeout,
}

#[derive(Default)]
struct Args {
    reserve: Option<i32>,
    ztest: bool,
    move_dy: Option<i32>,
    shot: Option<String>,
}

struct St {
    t0: Instant,
    args: Args,
    started: bool,
    start_hwnd: isize,
    test: isize,
    appbar: isize,
    timers: Vec<(usize, Act)>,
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut St) -> R) -> R {
    ST.with(|s| f(s.borrow_mut().as_mut().expect("state")))
}

macro_rules! log {
    ($($a:tt)*) => {{
        let ms = with(|s| s.t0.elapsed().as_millis());
        println!("[{ms:>5} ms] {}", format!($($a)*));
    }};
}

fn rc(r: RECT) -> String {
    format!("({},{},{},{}) {}x{}", r.left, r.top, r.right, r.bottom, r.right - r.left, r.bottom - r.top)
}

fn class_of(h: HWND) -> String {
    let mut b = [0u16; 256];
    // SAFETY: `b` is a live local slice.
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is a live local.
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

fn image_of(pid: u32) -> String {
    // SAFETY: handles are closed by the OS at exit; the buffer is a live local.
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        if QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok() {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }
}

fn is_start(h: HWND) -> bool {
    if class_of(h) != "Windows.UI.Core.CoreWindow" {
        return false;
    }
    let img = image_of(pid_of(h)).to_ascii_lowercase();
    img.ends_with("startmenuexperiencehost.exe") || img.ends_with("searchhost.exe")
}

fn token_summary(pid: u32) -> String {
    // SAFETY: plain token queries into live locals.
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return "no access".into() };
        let mut tok = HANDLE::default();
        if OpenProcessToken(p, TOKEN_QUERY, &mut tok).is_err() {
            return "no token".into();
        }
        let mut buf = [0u64; 32];
        let mut n = 0u32;
        let _ = GetTokenInformation(tok, TokenIntegrityLevel, Some(buf.as_mut_ptr() as *mut c_void), 256, &mut n);
        let sid = (*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid;
        let cnt = *GetSidSubAuthorityCount(sid);
        let rid = *GetSidSubAuthority(sid, u32::from(cnt) - 1);
        let mut ac = 0u32;
        let _ = GetTokenInformation(tok, TokenIsAppContainer, Some(&mut ac as *mut _ as *mut c_void), 4, &mut n);
        let mut ui = 0u32;
        let _ = GetTokenInformation(tok, TokenUIAccess, Some(&mut ui as *mut _ as *mut c_void), 4, &mut n);
        format!("integrity RID 0x{rid:X}, AppContainer {ac}, UIAccess {ui}")
    }
}

fn win_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: `r` is a live local.
    unsafe { let _ = GetWindowRect(h, &mut r); }
    r
}

fn frame(h: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: the attribute is a RECT of the size passed.
    unsafe {
        let _ = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut c_void, size_of::<RECT>() as u32);
    }
    r
}

fn cloaked(h: HWND) -> u32 {
    let mut c = 0u32;
    // SAFETY: the attribute is a u32.
    unsafe {
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as *mut c_void, 4);
    }
    c
}

fn ex_style(h: HWND) -> u32 {
    // SAFETY: plain call.
    unsafe { GetWindowLongW(h, GWL_EXSTYLE) as u32 }
}

fn all_windows() -> Vec<HWND> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        // SAFETY: `l` is the address of the Vec below.
        unsafe { (*(l.0 as *mut Vec<isize>)).push(h.0 as isize) };
        BOOL(1)
    }
    let mut v: Vec<isize> = Vec::new();
    // SAFETY: the callback runs synchronously and only touches `v`.
    unsafe { let _ = EnumWindows(Some(cb), LPARAM(&mut v as *mut _ as isize)); }
    v.into_iter().map(|h| HWND(h as *mut c_void)).collect()
}

fn monitors() -> Vec<(HMONITOR, MONITORINFO)> {
    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        // SAFETY: `l` is the address of the Vec below.
        unsafe { (*(l.0 as *mut Vec<HMONITOR>)).push(m) };
        BOOL(1)
    }
    let mut v: Vec<HMONITOR> = Vec::new();
    // SAFETY: synchronous callback.
    unsafe { let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize)); }
    v.into_iter()
        .map(|m| {
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            // SAFETY: `mi` has `cbSize` set.
            unsafe { let _ = GetMonitorInfoW(m, &mut mi); }
            (m, mi)
        })
        .collect()
}

fn primary() -> MONITORINFO {
    monitors().into_iter().map(|(_, mi)| mi).find(|mi| mi.dwFlags & 1 != 0).expect("primary monitor")
}

fn info() {
    for (i, (_, mi)) in monitors().iter().enumerate() {
        println!("monitor {i}{}: rcMonitor {} rcWork {}", if mi.dwFlags & 1 != 0 { " (primary)" } else { "" }, rc(mi.rcMonitor), rc(mi.rcWork));
    }
    // SAFETY: plain calls with literals and live locals.
    unsafe {
        let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
        let state = SHAppBarMessage(ABM_GETSTATE, &mut d);
        println!("ABM_GETSTATE = {state} (1 = autohide, 2 = always on top)");
        let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
        SHAppBarMessage(ABM_GETTASKBARPOS, &mut d);
        println!("ABM_GETTASKBARPOS: edge {} rc {}", d.uEdge, rc(d.rc));
        if let Ok(t) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            println!("Shell_TrayWnd: rect {} visible {} ex 0x{:X} {}", rc(win_rect(t)), IsWindowVisible(t).as_bool(), ex_style(t), token_summary(pid_of(t)));
        }
    }
    for h in all_windows() {
        let c = class_of(h);
        if c.starts_with("DesktopButBetter.") {
            // SAFETY: plain call.
            let vis = unsafe { IsWindowVisible(h) }.as_bool();
            println!("{c}: rect {} visible {vis} ex 0x{:X}", rc(win_rect(h)), ex_style(h));
        }
        if is_start(h) {
            println!("Start host CoreWindow {:?}: rect {} frame {} visible {} cloaked {} ex 0x{:X}; {}", h.0, rc(win_rect(h)), rc(frame(h)), unsafe { IsWindowVisible(h) }.as_bool(), cloaked(h), ex_style(h), token_summary(pid_of(h)));
        }
    }
    println!("this process: {}", token_summary(std::process::id()));
}

/// Geometry and z-order snapshot; the z-order list shows every visible, uncloaked window above Start (and Start).
fn snap(label: &str) {
    log!("--- snap {label}");
    let pm = primary();
    log!("primary rcMonitor {} rcWork {}", rc(pm.rcMonitor), rc(pm.rcWork));
    // SAFETY: plain calls with literals and live locals.
    unsafe {
        if let Ok(t) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            log!("Shell_TrayWnd rect {} visible {}", rc(win_rect(t)), IsWindowVisible(t).as_bool());
        }
        let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
        SHAppBarMessage(ABM_GETTASKBARPOS, &mut d);
        log!("ABM_GETTASKBARPOS edge {} rc {}", d.uEdge, rc(d.rc));
    }
    let test = with(|s| s.test);
    let wins = all_windows();
    let mut order = Vec::new();
    let mut start_idx = None;
    for (i, h) in wins.iter().enumerate() {
        let c = class_of(*h);
        // SAFETY: plain call.
        let vis = unsafe { IsWindowVisible(*h) }.as_bool();
        if c == "DesktopButBetter.Dock" && vis && win_rect(*h).top < pm.rcMonitor.bottom {
            log!("dbb Dock rect {} z-index {i}", rc(win_rect(*h)));
        }
        if is_start(*h) {
            log!(
                "Start {:?}: rect {} frame {} visible {vis} cloaked {} ex 0x{:X} z-index {i}",
                h.0, rc(win_rect(*h)), rc(frame(*h)), cloaked(*h), ex_style(*h)
            );
            start_idx = Some(i);
        }
        if h.0 as isize == test {
            order.push(format!("TEST@{i}"));
        } else if vis && cloaked(*h) == 0 && start_idx.is_none() && (c.starts_with("DesktopButBetter.") || ex_style(*h) & WS_EX_TOPMOST.0 != 0) {
            order.push(format!("{}{c}@{i}", if ex_style(*h) & WS_EX_TOPMOST.0 != 0 { "topmost:" } else { "" }));
        }
    }
    let sh = with(|s| s.start_hwnd);
    if sh != 0 {
        let h = HWND(sh as *mut c_void);
        // SAFETY: plain calls.
        let (root, owner, parent, vis) = unsafe { (GetAncestor(h, GA_ROOT), GetAncestor(h, GA_ROOTOWNER), GetAncestor(h, GA_PARENT), IsWindowVisible(h).as_bool()) };
        log!(
            "stored Start window {:?}: rect {} frame {} visible {vis} cloaked {} ex 0x{:X}; parent {:?} root {:?} rootowner {:?}; in EnumWindows: {}",
            h.0, rc(win_rect(h)), rc(frame(h)), cloaked(h), ex_style(h), parent.0, root.0, owner.0, wins.iter().any(|w| w.0 as isize == sh)
        );
    }
    log!("z-order, visible topmost/dbb windows above Start (top first) and TEST: {}", order.join(", "));
    if test != 0 {
        let r = win_rect(HWND(test as *mut c_void));
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        // SAFETY: screen DC for one pixel read.
        unsafe {
            let dc = GetDC(None);
            let px = GetPixel(dc, x, y);
            ReleaseDC(None, dc);
            let magenta = px.0 == 0x00FF00FF;
            log!("pixel at TEST centre ({x},{y}) = 0x{:06X} -> {}", px.0, if magenta { "TEST is on top of what is there" } else { "covered by something else" });
        }
    }
}

fn shot(label: &str) {
    let Some(prefix) = with(|s| s.args.shot.clone()) else { return };
    let pm = primary();
    let (w, h) = (1200, 1100.min(pm.rcMonitor.bottom - pm.rcMonitor.top));
    let x0 = (pm.rcMonitor.left + pm.rcMonitor.right) / 2 - w / 2;
    let y0 = pm.rcMonitor.bottom - h;
    // SAFETY: GDI calls on a screen DC and a compatible bitmap; the buffer holds w*h*4 bytes.
    unsafe {
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(Some(sdc));
        let bmp = CreateCompatibleBitmap(sdc, w, h);
        let old = SelectObject(mdc, bmp.into());
        let _ = BitBlt(mdc, 0, 0, w, h, Some(sdc), x0, y0, SRCCOPY);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        GetDIBits(mdc, bmp, 0, h as u32, Some(buf.as_mut_ptr() as *mut c_void), &mut bi, DIB_RGB_COLORS);
        SelectObject(mdc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
        let mut out = Vec::with_capacity(buf.len() + 54);
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&((buf.len() + 54) as u32).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&(-h).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&[0; 24]);
        out.extend_from_slice(&buf);
        let path = format!("{prefix}-{label}.bmp");
        let _ = std::fs::write(&path, out);
        log!("screenshot of x {x0}..{} y {y0}..{} -> {path}", x0 + w, y0 + h);
    }
}

fn schedule(delay_ms: u32, act: Act) {
    // SAFETY: a thread timer without a window; the id comes back in `WM_TIMER`'s `wParam`.
    let id = unsafe { SetTimer(None, 0, delay_ms.max(1), None) };
    with(|s| s.timers.push((id, act)));
}

unsafe extern "system" fn test_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> windows::Win32::Foundation::LRESULT {
    // SAFETY: plain default handling.
    unsafe { DefWindowProcW(h, m, w, l) }
}

fn make_test_window(around: RECT) {
    // SAFETY: registers a class and creates one popup; failures are logged.
    unsafe {
        let hi = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(test_proc),
            hInstance: hi.into(),
            lpszClassName: w!("StartPosTest"),
            hbrBackground: CreateSolidBrush(COLORREF(0x00FF00FF)),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let (cx, cy) = ((around.left + around.right) / 2, (around.top + around.bottom) / 2);
        match CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("StartPosTest"), w!("t"), WS_POPUP, cx - 120, cy - 50, 240, 100, None, None, Some(hi.into()), None) {
            Ok(t) => {
                let _ = ShowWindow(t, SW_SHOWNOACTIVATE);
                with(|s| s.test = t.0 as isize);
                log!("test window {:?} created over the Start body at ({}, {}), topmost, no-activate", t.0, cx - 120, cy - 50);
            }
            Err(e) => log!("test window failed: {e}"),
        }
    }
}

fn reserve(px: i32) {
    let pm = primary();
    // SAFETY: STATIC window as an app bar owner; app bar calls on live locals.
    unsafe {
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), w!("sp"), WS_POPUP, 0, 0, 1, 1, None, None, None, None) else {
            println!("appbar window failed");
            return;
        };
        let mk = |rc: RECT| APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: h, uCallbackMessage: 0x8001, uEdge: ABE_BOTTOM, rc, ..Default::default() };
        let mut d = mk(pm.rcMonitor);
        let ok = SHAppBarMessage(ABM_NEW, &mut d);
        let mut d = mk(pm.rcMonitor);
        SHAppBarMessage(ABM_QUERYPOS, &mut d);
        d.rc.top = d.rc.bottom - px;
        SHAppBarMessage(ABM_SETPOS, &mut d);
        with(|s| s.appbar = h.0 as isize);
        log!("app bar ABM_NEW={ok}, strip {} reserved", rc(d.rc));
    }
}

fn unreserve() {
    let h = with(|s| s.appbar);
    if h != 0 {
        let h = HWND(h as *mut c_void);
        // SAFETY: removes the bar registered above.
        unsafe {
            let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: h, ..Default::default() };
            SHAppBarMessage(ABM_REMOVE, &mut d);
            let _ = DestroyWindow(h);
        }
        with(|s| s.appbar = 0);
    }
}

fn post_tasklist() -> bool {
    // SAFETY: plain calls.
    unsafe {
        FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null())
            .and_then(|t| PostMessageW(Some(t), WM_SYSCOMMAND, WPARAM(SC_TASKLIST as usize), LPARAM(0)))
            .is_ok()
    }
}

fn run(act: Act) {
    match act {
        Act::Open => {
            log!("posting SC_TASKLIST to Shell_TrayWnd");
            snap("before-open");
            if !post_tasklist() {
                log!("post failed");
                schedule(1, Act::Quit);
            } else {
                schedule(3000, Act::Timeout);
            }
        }
        Act::Snap(l) => snap(l),
        Act::ZStart => {
            let sh = HWND(with(|s| s.start_hwnd) as *mut c_void);
            let r = frame(sh);
            make_test_window(r);
        }
        Act::Reassert => {
            let t = with(|s| s.test);
            if t != 0 {
                // SAFETY: re-assert topmost on our own window.
                let r = unsafe { SetWindowPos(HWND(t as *mut c_void), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE) };
                log!("SetWindowPos(HWND_TOPMOST) on TEST after Start is up: {:?}", r.is_ok());
            }
        }
        Act::ZEnd => {
            let t = with(|s| std::mem::take(&mut s.test));
            if t != 0 {
                // SAFETY: destroys our window.
                unsafe { let _ = DestroyWindow(HWND(t as *mut c_void)); }
            }
        }
        Act::Move(dy) => {
            let sh = HWND(with(|s| s.start_hwnd) as *mut c_void);
            let r = win_rect(sh);
            log!("moving Start window by dy {dy}: rect before {}", rc(r));
            // SAFETY: SetWindowPos on a foreign window; failure is expected and logged.
            let res = unsafe { SetWindowPos(sh, None, r.left, r.top + dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
            match res {
                Ok(()) => log!("SetWindowPos returned OK"),
                Err(e) => log!("SetWindowPos failed: {e}"),
            }
        }
        Act::Shot(l) => shot(l),
        Act::Close => {
            log!("closing Start: posting SC_TASKLIST again (toggle)");
            post_tasklist();
        }
        Act::Timeout => {
            if !with(|s| s.started) {
                log!("Start did not become the foreground window within 3 s");
                snap("timeout");
                schedule(1, Act::Quit);
            }
        }
        Act::Quit => {
            unreserve();
            log!("done");
            // SAFETY: ends the loop.
            unsafe { PostQuitMessage(0) };
        }
    }
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _ev: u32, hwnd: HWND, _o: i32, _c: i32, _t: u32, _ms: u32) {
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let (c, img) = (class_of(hwnd), image_of(pid_of(hwnd)));
    log!("EVENT_SYSTEM_FOREGROUND -> {:?} class {c} image {}", hwnd.0, img.rsplit('\\').next().unwrap_or(""));
    if with(|s| s.started) || !(is_start(hwnd) || (!root.0.is_null() && is_start(root))) {
        return;
    }
    let sh = if is_start(hwnd) { hwnd } else { root };
    let (ztest, mv) = with(|s| {
        s.started = true;
        s.start_hwnd = sh.0 as isize;
        (s.args.ztest, s.args.move_dy)
    });
    log!("Start is the foreground window: {:?}; {}", sh.0, token_summary(pid_of(sh)));
    for (t, l) in [(0, "t0"), (150, "t150"), (400, "t400"), (900, "t900")] {
        schedule(t, Act::Snap(l));
    }
    let mut t = 1000;
    if ztest {
        schedule(t, Act::ZStart);
        schedule(t + 150, Act::Snap("ztest"));
        schedule(t + 200, Act::Shot("ztest"));
        schedule(t + 300, Act::Reassert);
        schedule(t + 450, Act::Snap("ztest-reasserted"));
        schedule(t + 500, Act::Shot("ztest-reasserted"));
        schedule(t + 600, Act::ZEnd);
        t += 700;
    }
    if let Some(dy) = mv {
        schedule(t, Act::Move(dy));
        for (d, l) in [(5, "move+5"), (60, "move+60"), (300, "move+300"), (1000, "move+1000")] {
            schedule(t + d, Act::Snap(l));
        }
        schedule(t + 1100, Act::Shot("move"));
        t += 1200;
    }
    schedule(t, Act::Close);
    schedule(t + 700, Act::Snap("closed"));
    schedule(t + 800, Act::Quit);
}

fn main() {
    // SAFETY: first call of the process.
    unsafe { let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
    let a: Vec<String> = std::env::args().skip(1).collect();
    let opt = |n: &str| a.iter().position(|x| x == n).and_then(|i| a.get(i + 1)).cloned();
    match a.first().map(String::as_str) {
        Some("info") | None => {
            info();
            return;
        }
        Some("open") => {}
        Some(x) => {
            eprintln!("unknown command {x}");
            return;
        }
    }
    let args = Args {
        reserve: opt("--reserve").and_then(|v| v.parse().ok()),
        ztest: a.iter().any(|x| x == "--ztest"),
        move_dy: opt("--move").and_then(|v| v.parse().ok()),
        shot: opt("--shot"),
    };
    ST.with(|s| *s.borrow_mut() = Some(St { t0: Instant::now(), args, started: false, start_hwnd: 0, test: 0, appbar: 0, timers: vec![] }));
    // SAFETY: one foreground hook on this thread's message loop (out of context: the callback runs in `GetMessageW`).
    let hook = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, Some(HMODULE::default()), Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT) };
    let fg = unsafe { GetForegroundWindow() };
    log!("foreground at start: {:?} {} ({})", fg.0, class_of(fg), image_of(pid_of(fg)).rsplit('\\').next().unwrap_or("").to_string());
    match with(|s| s.args.reserve) {
        Some(px) => {
            reserve(px);
            schedule(500, Act::Open);
        }
        None => schedule(1, Act::Open),
    }
    let mut msg = MSG::default();
    // SAFETY: a normal message loop; thread timers are handled before dispatch.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_TIMER && msg.hwnd.0.is_null() {
                let id = msg.wParam.0;
                let _ = KillTimer(None, id);
                let act = with(|s| s.timers.iter().position(|(i, _)| *i == id).map(|p| s.timers.remove(p).1));
                if let Some(act) = act {
                    run(act);
                }
            } else {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let _ = UnhookWinEvent(hook);
    }
    let _ = POINT::default();
}
