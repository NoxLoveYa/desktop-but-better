//! The Win32 side of S3: a top-level `Shell_TrayWnd` window, forwarding to explorer's, logging, icon extraction.
//!
//! Everything that touches untrusted data goes through [`crate::payload::parse`]; this file only copies the bytes out of
//! the `COPYDATASTRUCT` (size capped first) and calls the pure code.

use crate::payload::{self, flag_names, nim_name, Packet, NIF_ICON, NIM_ADD, NIM_MODIFY, NIM_SETVERSION};
use crate::policy;
use crate::table::{callback_params, IconTable, WM_MOUSEMOVE};
use ::windows::core::{w, BOOL, PCWSTR, PWSTR};
use ::windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, WPARAM};
use ::windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use ::windows::Win32::System::Console::{SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_C_EVENT};
use ::windows::Win32::System::DataExchange::{GetClipboardFormatNameW, COPYDATASTRUCT};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowExW, FindWindowW, GetCursorPos,
    GetMessageW, GetShellWindow, GetWindowThreadProcessId, InSendMessageEx, IsWindow, KillTimer, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SendMessageTimeoutW, SetTimer, SetWindowPos,
    ShowWindow, TranslateMessage, UnregisterClassW, HICON, HWND_BROADCAST, HWND_TOPMOST, ICONINFO, MSG, SMTO_ABORTIFHUNG,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WM_CLOSE, WM_DESTROY, WM_ENDSESSION, WM_QUERYENDSESSION,
    WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use ::windows::Win32::UI::WindowsAndMessaging::GetIconInfo;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::ffi::c_void;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Instant;

pub const CLASS: &str = "Shell_TrayWnd";
/// `COPYDATASTRUCT.dwData` of a tray message (assumption A1).
const DW_DATA_TRAY: usize = 1;
/// Timeout of one forwarded message. Our thread is blocked meanwhile, so it is short.
const FORWARD_TIMEOUT_MS: u32 = 2000;
/// Forwards slower than this get a note in the log.
const SLOW_MS: u128 = 100;
const MAX_ICON_FILES: u32 = 300;
const MAX_SHAPE_FILES: usize = 12;
const MAX_OTHER_LOGGED: usize = 64;

const TIMER_EXIT: usize = 1;
const TIMER_POKE: usize = 2;
pub const POKE_DELAY_MS: u32 = 3000;

pub struct Options {
    /// Window class: `Shell_TrayWnd`, or a private name for the self-test (no explorer, no broadcast).
    pub class: String,
    /// Run a sender thread that posts synthetic tray messages to our window, then closes it.
    pub selftest: bool,
    pub poke_delay_ms: u32,
    /// 0: until Ctrl+C.
    pub seconds: u32,
    pub out_dir: PathBuf,
    pub show: bool,
    pub initial_broadcast: bool,
    pub poke: Option<String>,
}

#[derive(Default)]
struct Stats {
    nim: BTreeMap<u32, u32>,
    parse_errors: u32,
    forwarded: u32,
    explorer_true: u32,
    explorer_false: u32,
    timeouts: u32,
    no_explorer: u32,
    slow: u32,
    not_first: u32,
    other: BTreeMap<u32, u32>,
}

struct Host {
    start: Instant,
    log: std::fs::File,
    out_dir: PathBuf,
    ours: isize,
    explorer: isize,
    table: IconTable,
    stats: Stats,
    shapes: HashSet<(usize, usize)>,
    icon_hashes: HashSet<u64>,
    icon_files: u32,
    /// Window -> (pid, exe) as seen when its icon was added: the window may be gone by the summary.
    owners: std::collections::HashMap<isize, (u32, String)>,
    other_seen: HashSet<u32>,
    poke: Option<String>,
    /// The window class we registered (a private one in the self-test).
    class: Vec<u16>,
    /// The class is `Shell_TrayWnd`: forward to explorer. False in the self-test, which never touches explorer.
    real: bool,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

/// The window the console handler posts `WM_CLOSE` to (another thread runs the handler).
static CTRL_TARGET: AtomicIsize = AtomicIsize::new(0);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hwnd_of(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

fn raw(h: HWND) -> isize {
    h.0 as isize
}

fn pid_of(h: isize) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` outlives the call; an invalid handle gives 0.
    unsafe { GetWindowThreadProcessId(hwnd_of(h), Some(&mut pid)) };
    pid
}

/// File name of the image of `pid`, or `?`.
pub fn exe_of(pid: u32) -> String {
    if pid == 0 {
        return "?".to_owned();
    }
    // SAFETY: the handle is closed below; the buffer outlives the call and `len` is its size in characters.
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return "?".to_owned() };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(p);
        if !ok {
            return "?".to_owned();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit(['\\', '/']).next().unwrap_or("?").to_owned()
    }
}

/// Explorer's own `Shell_TrayWnd`: the one owned by the process of the shell (desktop) window, never `skip` (ours).
pub fn find_explorer_tray(skip: isize) -> Option<(isize, u32)> {
    // SAFETY: no arguments.
    let shell = raw(unsafe { GetShellWindow() });
    if shell == 0 {
        return None;
    }
    let shell_pid = pid_of(shell);
    if shell_pid == 0 {
        return None;
    }
    let class = wide(CLASS);
    let mut prev: Option<HWND> = None;
    for _ in 0..64 {
        // SAFETY: `class` is NUL-terminated and outlives the call.
        match unsafe { FindWindowExW(None, prev, PCWSTR(class.as_ptr()), PCWSTR::null()) } {
            Ok(h) if !h.0.is_null() => {
                if raw(h) != skip && pid_of(raw(h)) == shell_pid {
                    return Some((raw(h), shell_pid));
                }
                prev = Some(h);
            }
            _ => break,
        }
    }
    None
}

/// What `FindWindow("Shell_TrayWnd")` returns now: the window an app that looks the taskbar up reaches first.
fn first_tray(class: &[u16]) -> isize {
    // SAFETY: `class` is NUL-terminated and outlives the call.
    unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }.map(raw).unwrap_or(0)
}

fn taskbar_created() -> u32 {
    // SAFETY: the name is a NUL-terminated literal.
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

/// Tell every top-level window that a taskbar (re)appeared: apps add their icons again to whoever answers first.
pub fn broadcast_taskbar_created() -> bool {
    let msg = taskbar_created();
    // SAFETY: a broadcast of a registered message with no payload.
    unsafe { PostMessageW(Some(HWND_BROADCAST), msg, WPARAM(0), LPARAM(0)) }.is_ok()
}

fn registered_name(msg: u32) -> Option<String> {
    if msg < policy::REGISTERED_FIRST {
        return None;
    }
    let mut buf = [0u16; 128];
    // SAFETY: the buffer outlives the call; the length comes from the slice.
    let n = unsafe { GetClipboardFormatNameW(msg, &mut buf) };
    (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize]))
}

fn hex_head(b: &[u8], n: usize) -> String {
    let mut s = String::new();
    for (i, x) in b.iter().take(n).enumerate() {
        if i > 0 && i % 4 == 0 {
            s.push(' ');
        }
        let _ = write!(s, "{x:02x}");
    }
    s
}

fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, x| (h ^ u64::from(*x)).wrapping_mul(0x100_0000_01b3))
}

/// An icon's pixels as RGBA, from a `HICON` value of any process (user handles are session-wide).
fn icon_rgba(hicon: isize) -> Result<(u32, u32, Vec<u8>), String> {
    let mut info = ICONINFO::default();
    // SAFETY: `info` outlives the call; an invalid handle makes the call fail.
    unsafe { GetIconInfo(HICON(hicon as *mut c_void), &mut info) }.map_err(|e| format!("GetIconInfo: {e}"))?;
    let color = info.hbmColor;
    let mask = info.hbmMask;
    let result = (|| {
        if color.is_invalid() {
            return Err("monochrome icon (no colour bitmap)".to_owned());
        }
        let mut bm = BITMAP::default();
        // SAFETY: `bm` outlives the call and the size is its own.
        let got = unsafe {
            GetObjectW(HGDIOBJ(color.0), std::mem::size_of::<BITMAP>() as i32, Some((&mut bm as *mut BITMAP).cast()))
        };
        if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 || bm.bmWidth > 1024 || bm.bmHeight > 1024 {
            return Err(format!("GetObject: {got}, {}x{}", bm.bmWidth, bm.bmHeight));
        }
        let (w, h) = (bm.bmWidth as u32, bm.bmHeight as u32);
        let read = |bmp: HBITMAP| -> Result<Vec<u8>, String> {
            let mut hdr = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut buf = vec![0u8; (w * h * 4) as usize];
            // SAFETY: the screen DC is released below; `buf` holds w*h 32-bit pixels, as the header says.
            let lines = unsafe {
                let dc = GetDC(None);
                let n = GetDIBits(dc, bmp, 0, h, Some(buf.as_mut_ptr().cast()), &mut hdr, DIB_RGB_COLORS);
                ReleaseDC(None, dc);
                n
            };
            if lines == 0 {
                return Err("GetDIBits failed".to_owned());
            }
            Ok(buf)
        };
        let mut px = read(color)?;
        // An icon whose colour bitmap has no alpha channel gets its transparency from the AND mask (black = opaque).
        if px.as_chunks::<4>().0.iter().all(|p| p[3] == 0) && !mask.is_invalid() {
            if let Ok(m) = read(mask) {
                for (p, mp) in px.as_chunks_mut::<4>().0.iter_mut().zip(m.as_chunks::<4>().0) {
                    p[3] = if mp[0] == 0 { 255 } else { 0 };
                }
            }
        }
        for p in px.as_chunks_mut::<4>().0 {
            p.swap(0, 2); // BGRA -> RGBA
        }
        Ok((w, h, px))
    })();
    // SAFETY: the bitmaps came from GetIconInfo and belong to us now.
    unsafe {
        if !color.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(color.0));
        }
        if !mask.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(mask.0));
        }
    }
    result
}

impl Host {
    fn log(&mut self, line: &str) {
        let ms = self.start.elapsed().as_millis();
        let text = format!("[{ms:>7} ms] {line}");
        println!("{text}");
        let _ = writeln!(self.log, "{text}");
    }

    fn explorer_tray(&mut self) -> Option<HWND> {
        if !self.real {
            return None;
        }
        // SAFETY: IsWindow accepts any handle value.
        if self.explorer == 0 || !unsafe { IsWindow(Some(hwnd_of(self.explorer))) }.as_bool() {
            match find_explorer_tray(self.ours) {
                Some((h, pid)) => {
                    self.explorer = h;
                    let line = format!("explorer tray window: {h:#x} (pid {pid})");
                    self.log(&line);
                }
                None => {
                    self.explorer = 0;
                    return None;
                }
            }
        }
        Some(hwnd_of(self.explorer))
    }

    /// Save the icon as a PNG once per distinct picture; returns a note for the log line.
    fn dump_icon(&mut self, pid: u32, exe: &str, uid: u32, hicon: isize) -> String {
        if hicon == 0 {
            return "icon none".to_owned();
        }
        match icon_rgba(hicon) {
            Err(e) => format!("icon {hicon:#x} unreadable ({e})"),
            Ok((w, h, px)) => {
                let hash = fnv(&px) ^ (u64::from(w) << 40) ^ (u64::from(h) << 20);
                if !self.icon_hashes.insert(hash) {
                    return format!("icon {w}x{h} (same picture as an earlier one)");
                }
                if self.icon_files >= MAX_ICON_FILES {
                    return format!("icon {w}x{h} (file limit reached)");
                }
                self.icon_files += 1;
                let safe: String = exe.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
                let path = self.out_dir.join(format!("icon-{:03}-{pid}-{safe}-{uid}.png", self.icon_files));
                match image::save_buffer(&path, &px, w, h, image::ColorType::Rgba8) {
                    Ok(()) => format!("icon {w}x{h} -> {}", path.display()),
                    Err(e) => format!("icon {w}x{h} (png failed: {e})"),
                }
            }
        }
    }

    fn save_shape(&mut self, dw: usize, bytes: &[u8]) -> String {
        if self.shapes.len() >= MAX_SHAPE_FILES || !self.shapes.insert((dw, bytes.len())) {
            return String::new();
        }
        let path = self.out_dir.join(format!("payload-dw{dw}-len{}.bin", bytes.len()));
        match std::fs::write(&path, bytes) {
            Ok(()) => format!(" saved {}", path.display()),
            Err(e) => format!(" (save failed: {e})"),
        }
    }

    /// Everything about one `WM_COPYDATA` except the forwarding: parse, table, log text, icon file.
    fn analyse(&mut self, dw: usize, bytes: &[u8], sender: isize) -> String {
        if dw != DW_DATA_TRAY {
            let saved = self.save_shape(dw, bytes);
            return format!(
                "WM_COPYDATA dwData={dw} len={} from {sender:#x} (pid {}, {}) head={}{saved}",
                bytes.len(),
                pid_of(sender),
                exe_of(pid_of(sender)),
                hex_head(bytes, 48)
            );
        }
        match payload::parse(bytes) {
            Err(e) => {
                self.stats.parse_errors += 1;
                let saved = self.save_shape(dw, bytes);
                format!("TRAY payload not understood: {e}; len={} head={}{saved}", bytes.len(), hex_head(bytes, 48))
            }
            Ok(p) => self.describe(&p, bytes, sender),
        }
    }

    fn describe(&mut self, p: &Packet, bytes: &[u8], sender: isize) -> String {
        *self.stats.nim.entry(p.message).or_default() += 1;
        let n = &p.nid;
        let pid = pid_of(n.hwnd);
        let exe = exe_of(pid);
        if pid != 0 {
            self.owners.insert(n.hwnd, (pid, exe.clone()));
        }
        let saved = self.save_shape(DW_DATA_TRAY, bytes);
        let icon = if matches!(p.message, NIM_ADD | NIM_MODIFY) && n.flags & NIF_ICON != 0 {
            format!(" | {}", self.dump_icon(pid, &exe, n.uid, n.hicon))
        } else {
            String::new()
        };
        let outcome = self.table.apply(p);
        let ver = if p.message == NIM_SETVERSION { format!(" setversion={}", n.version_or_timeout) } else { String::new() };
        let guid = n.guid.filter(|g| *g != [0; 16]).map(|g| format!(" guid={}", hex_head(&g, 16))).unwrap_or_default();
        format!(
            "{} app pid={pid} ({exe}) hwnd={:#x} (sender {sender:#x}) id={} flags={} {}{}({}{}) off={} tail={} \
             cb_msg={:#x} hicon={:#x} tip={:?}{ver}{guid}{icon} | table: {outcome:?} ({} icons){saved}",
            nim_name(p.message),
            n.hwnd,
            n.uid,
            flag_names(n.flags),
            n.layout,
            n.tier,
            n.cb_size,
            if p.ambiguous { ", layout guessed" } else { "" },
            p.nid_offset,
            p.tail_len,
            n.callback_msg,
            n.hicon,
            n.tip,
            self.table.len()
        )
    }

    fn summary(&mut self) {
        let nim: Vec<String> = self.stats.nim.iter().map(|(m, c)| format!("{}={c}", nim_name(*m))).collect();
        let line = format!(
            "SUMMARY nim [{}] parse errors {} | forwarded {} (explorer TRUE {}, FALSE {}, timeouts {}, no explorer window {}, \
             slower than {SLOW_MS} ms {}) | calls where FindWindow did not return us first: {}",
            nim.join(" "),
            self.stats.parse_errors,
            self.stats.forwarded,
            self.stats.explorer_true,
            self.stats.explorer_false,
            self.stats.timeouts,
            self.stats.no_explorer,
            self.stats.slow,
            self.stats.not_first
        );
        self.log(&line);
        let other: Vec<String> = self
            .stats
            .other
            .iter()
            .map(|(m, c)| {
                let name = registered_name(*m).map(|n| format!(" {n:?}")).unwrap_or_default();
                format!("{m:#x}{name} x{c} ({})", if policy::should_forward(*m) { "forwarded" } else { "not forwarded" })
            })
            .collect();
        if !other.is_empty() {
            self.log(&format!("SUMMARY other messages: {}", other.join(", ")));
        }
        let icons: Vec<String> = self
            .table
            .sorted()
            .iter()
            .map(|i| {
                let (pid, exe) = self.owners.get(&i.hwnd).cloned().unwrap_or((0, "?".to_owned()));
                format!(
                    "  pid={pid} ({exe}) hwnd={:#x} id={} version={} cb_msg={:#x} tip={:?}",
                    i.hwnd,
                    i.uid,
                    i.version,
                    i.callback_msg,
                    i.tip
                )
            })
            .collect();
        self.log(&format!("SUMMARY icon table: {} icons", icons.len()));
        for l in icons {
            self.log(&l);
        }
    }

    fn poke(&mut self) {
        let Some(pat) = self.poke.clone() else { return };
        let mut p = POINT::default();
        // SAFETY: `p` outlives the call.
        let _ = unsafe { GetCursorPos(&mut p) };
        let targets: Vec<_> = self
            .table
            .sorted()
            .into_iter()
            .filter(|i| i.callback_msg != 0 && exe_of(pid_of(i.hwnd)).to_ascii_lowercase().contains(&pat.to_ascii_lowercase()))
            .cloned()
            .collect();
        if targets.is_empty() {
            self.log(&format!("poke {pat:?}: no icon of that exe with a callback message"));
        }
        for i in targets {
            let (wp, lp) = callback_params(i.version, WM_MOUSEMOVE, i.uid, p.x, p.y);
            // SAFETY: posts a message; a window of a higher integrity level refuses it (UIPI), which the result shows.
            let r = unsafe { PostMessageW(Some(hwnd_of(i.hwnd)), i.callback_msg, WPARAM(wp), LPARAM(lp)) };
            self.log(&format!(
                "poke: WM_MOUSEMOVE to pid {} id {} (version {}, cb_msg {:#x}, wParam {wp:#x}, lParam {lp:#x}) -> {}",
                pid_of(i.hwnd),
                i.uid,
                i.version,
                i.callback_msg,
                if r.is_ok() { "posted".to_owned() } else { format!("failed: {:?}", r.err()) }
            ));
        }
    }
}

/// Run `f` on the host unless it is borrowed already (a message sent to us while we log or forward).
fn with_host<R>(f: impl FnOnce(&mut Host) -> R) -> Option<R> {
    HOST.with(|h| h.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

/// Send `msg` to explorer's tray with a timeout and return its result. `None`: no explorer window or no answer.
fn forward(msg: u32, wp: WPARAM, lp: LPARAM) -> (Option<LRESULT>, u128, &'static str) {
    let target = with_host(|h| h.explorer_tray()).flatten();
    let Some(target) = target else { return (None, 0, "no explorer tray window") };
    let t = Instant::now();
    // A message that arrived by PostMessage cannot be answered; post it on. (WM_COPYDATA is always sent.)
    // SAFETY: no reserved argument.
    let sent = unsafe { InSendMessageEx(None) } != 0;
    if !sent && msg != policy::WM_COPYDATA {
        // SAFETY: posts a message to a window of the shell process.
        let ok = unsafe { PostMessageW(Some(target), msg, wp, lp) }.is_ok();
        return (ok.then_some(LRESULT(0)), t.elapsed().as_millis(), if ok { "posted" } else { "post failed" });
    }
    let mut result = 0usize;
    // SAFETY: for WM_COPYDATA `lp` is the COPYDATASTRUCT the system gave us, valid until we return; the system copies it
    // again for the target process. `result` outlives the call.
    let r = unsafe { SendMessageTimeoutW(target, msg, wp, lp, SMTO_ABORTIFHUNG, FORWARD_TIMEOUT_MS, Some(&mut result)) };
    let ms = t.elapsed().as_millis();
    if r.0 == 0 {
        (None, ms, "timeout or hung")
    } else {
        (Some(LRESULT(result as isize)), ms, "sent")
    }
}

fn on_copydata(wp: WPARAM, lp: LPARAM) -> LRESULT {
    let cds = lp.0 as *const COPYDATASTRUCT;
    let sender = wp.0 as isize;
    let mut desc = String::from("WM_COPYDATA without data");
    if !cds.is_null() {
        // SAFETY: for WM_COPYDATA the system passes a valid COPYDATASTRUCT whose lpData addresses cbData readable bytes
        // for the duration of this call. The size is capped before the slice is made; the bytes are copied out.
        let (dw, bytes) = unsafe {
            let c = &*cds;
            let len = c.cbData as usize;
            if c.lpData.is_null() || len == 0 {
                (c.dwData, Vec::new())
            } else if len > payload::MAX_PAYLOAD {
                (c.dwData, vec![0u8; 0])
            } else {
                (c.dwData, std::slice::from_raw_parts(c.lpData as *const u8, len).to_vec())
            }
        };
        desc = with_host(|h| h.analyse(dw, &bytes, sender)).unwrap_or_else(|| "WM_COPYDATA while busy (not analysed)".to_owned());
    }
    let (reply, ms, how) = forward(policy::WM_COPYDATA, wp, lp);
    let first = with_host(|h| first_tray(&h.class)).unwrap_or(0);
    with_host(|h| {
        h.stats.forwarded += 1;
        let verdict = match reply {
            Some(r) if r.0 != 0 => {
                h.stats.explorer_true += 1;
                "TRUE".to_owned()
            }
            Some(_) => {
                h.stats.explorer_false += 1;
                "FALSE".to_owned()
            }
            None => {
                if how == "no explorer tray window" {
                    h.stats.no_explorer += 1;
                } else {
                    h.stats.timeouts += 1;
                }
                format!("none ({how})")
            }
        };
        if ms >= SLOW_MS {
            h.stats.slow += 1;
        }
        let reach = if first == h.ours {
            "ours"
        } else {
            h.stats.not_first += 1;
            "NOT ours (explorer's, or another)"
        };
        let line = format!("{desc} || explorer replied {verdict} in {ms} ms; FindWindow first: {reach}");
        h.log(&line);
    });
    reply.unwrap_or(LRESULT(0))
}

/// Forward a message other than `WM_COPYDATA`; note it in the log the first time its code is seen.
fn on_other(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let fwd = policy::should_forward(msg);
    with_host(|host| {
        *host.stats.other.entry(msg).or_default() += 1;
        if policy::is_interesting(msg) && host.other_seen.len() < MAX_OTHER_LOGGED && host.other_seen.insert(msg) {
            let name = registered_name(msg).map(|n| format!(" {n:?}")).unwrap_or_default();
            let line = format!(
                "message {msg:#x}{name} wParam={:#x} lParam={:#x} ({})",
                wp.0,
                lp.0,
                if fwd { "forwarded" } else { "not forwarded" }
            );
            host.log(&line);
        }
    });
    if !fwd {
        // SAFETY: default handling of a message of our own window.
        return unsafe { DefWindowProcW(h, msg, wp, lp) };
    }
    forward(msg, wp, lp).0.unwrap_or(LRESULT(0))
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        policy::WM_COPYDATA => on_copydata(wp, lp),
        WM_TIMER => {
            // SAFETY: the timers were created by `run` for this window.
            unsafe { KillTimer(Some(h), wp.0).ok() };
            match wp.0 {
                TIMER_EXIT => {
                    let _ = with_host(|host| host.log("auto-exit timer: closing"));
                    // SAFETY: closes our own window on its own thread.
                    unsafe { DestroyWindow(h).ok() };
                }
                TIMER_POKE => {
                    with_host(|host| host.poke());
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: closes our own window on its own thread.
            unsafe { DestroyWindow(h).ok() };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends the message loop of this thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wp.0 != 0 {
                // SAFETY: closes our own window on its own thread.
                unsafe { DestroyWindow(h).ok() };
            }
            LRESULT(0)
        }
        _ => on_other(h, msg, wp, lp),
    }
}

unsafe extern "system" fn ctrl_handler(kind: u32) -> BOOL {
    if matches!(kind, CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT) {
        let h = CTRL_TARGET.load(Ordering::SeqCst);
        if h != 0 {
            // SAFETY: PostMessage is safe from any thread; the window closes on its own thread.
            let _ = unsafe { PostMessageW(Some(hwnd_of(h)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        return BOOL(1);
    }
    BOOL(0)
}

/// Destroys the window and tells apps to go back to explorer, on every way out including a panic that unwinds.
struct Restore {
    hwnd: HWND,
    class: Vec<u16>,
    /// Only a real `Shell_TrayWnd` run tells the apps.
    broadcast: bool,
}

impl Drop for Restore {
    fn drop(&mut self) {
        // SAFETY: the window belongs to this thread; destroying a window that is gone fails harmlessly.
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
            if let Ok(inst) = GetModuleHandleW(None) {
                let _ = UnregisterClassW(PCWSTR(self.class.as_ptr()), Some(inst.into()));
            }
        }
        CTRL_TARGET.store(0, Ordering::SeqCst);
        if self.broadcast {
            let ok = broadcast_taskbar_created();
            println!("restore: window destroyed, TaskbarCreated broadcast {}", if ok { "posted" } else { "failed" });
        } else {
            println!("restore: window destroyed (self-test: no broadcast)");
        }
    }
}

/// The self-test sender: synthetic tray messages from a second thread (a real cross-thread `WM_COPYDATA`), then close.
fn selftest_sender(target: isize) {
    use crate::payload::synth::{build, Spec};
    use crate::payload::{Layout, Tier, NIM_DELETE, NIM_SETVERSION};
    use ::windows::Win32::UI::WindowsAndMessaging::{LoadIconW, SendMessageW, IDI_APPLICATION};
    let to = hwnd_of(target);
    let send = |dw: usize, bytes: &[u8]| {
        let cds = COPYDATASTRUCT { dwData: dw, cbData: bytes.len() as u32, lpData: bytes.as_ptr() as *mut c_void };
        // SAFETY: `cds` and `bytes` outlive the call; SendMessage returns after the window procedure has run.
        unsafe { SendMessageW(to, policy::WM_COPYDATA, Some(WPARAM(0x1234)), Some(LPARAM(&cds as *const _ as isize))) };
    };
    // SAFETY: a stock icon handle needs no cleanup.
    let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }.map_or(0, |i| i.0 as isize);
    let base = Spec { hwnd: target, uid: 1, hicon: icon, tip: "selftest".to_owned(), ..Spec::default() };
    send(DW_DATA_TRAY, &build(&base));
    send(DW_DATA_TRAY, &build(&Spec { message: NIM_SETVERSION, version_or_timeout: 4, ..base.clone() }));
    send(DW_DATA_TRAY, &build(&Spec { message: NIM_MODIFY, tip: "selftest 2".to_owned(), ..base.clone() }));
    send(DW_DATA_TRAY, &build(&Spec { layout: Layout::X86, tier: Tier::V3, uid: 2, hicon: 0, ..base.clone() }));
    let mut bad = build(&base);
    bad.truncate(100);
    send(DW_DATA_TRAY, &bad); // truncated
    send(DW_DATA_TRAY, &[]); // empty
    send(0, &[1, 2, 3, 4, 5, 6, 7, 8]); // another dwData
    // SAFETY: a plain message to our own window (it is not forwarded: there is no explorer in the self-test).
    unsafe { SendMessageW(to, 0x0405, Some(WPARAM(9)), Some(LPARAM(8))) };
    send(DW_DATA_TRAY, &build(&Spec { message: NIM_DELETE, uid: 2, hicon: 0, ..base.clone() }));
    // The poke timer (300 ms) fires before this close.
    std::thread::sleep(std::time::Duration::from_millis(700));
    // SAFETY: posts a message to our window.
    let _ = unsafe { PostMessageW(Some(to), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

pub fn run(opts: &Options) -> Result<(), String> {
    std::fs::create_dir_all(&opts.out_dir).map_err(|e| format!("create {}: {e}", opts.out_dir.display()))?;
    let log = std::fs::File::create(opts.out_dir.join("log.txt")).map_err(|e| format!("log file: {e}"))?;
    let real = opts.class == CLASS;
    let class = wide(&opts.class);
    // SAFETY: no arguments.
    let inst = unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandle: {e}"))?;

    let explorer = if real { find_explorer_tray(0) } else { None };
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wndproc),
        hInstance: inst.into(),
        lpszClassName: PCWSTR(class.as_ptr()),
        ..Default::default()
    };
    // SAFETY: `wc` and the class name outlive the call.
    if unsafe { RegisterClassExW(&wc) } == 0 {
        return Err(format!("RegisterClassEx: {}", ::windows::core::Error::from_thread()));
    }
    // An empty title and a hidden, unowned popup: the phase 1 guard needs both to ignore the window (plus: not owned by the
    // shell process, which it is not).
    // SAFETY: the class is registered; every pointer outlives the call.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class.as_ptr()),
            w!(""),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(inst.into()),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowEx: {e}"))?;
    let _restore = Restore { hwnd, class: class.clone(), broadcast: real };
    CTRL_TARGET.store(raw(hwnd), Ordering::SeqCst);
    // SAFETY: the handler is a plain function; it only posts a message.
    let _ = unsafe { SetConsoleCtrlHandler(Some(ctrl_handler), true) };

    let mut host = Host {
        start: Instant::now(),
        log,
        out_dir: opts.out_dir.clone(),
        ours: raw(hwnd),
        explorer: explorer.map_or(0, |(h, _)| h),
        table: IconTable::default(),
        stats: Stats::default(),
        shapes: HashSet::new(),
        icon_hashes: HashSet::new(),
        icon_files: 0,
        owners: std::collections::HashMap::new(),
        other_seen: HashSet::new(),
        poke: opts.poke.clone(),
        class: class.clone(),
        real,
    };
    host.log(&format!("tray-host: our window {:#x} (class {}, pid {})", raw(hwnd), opts.class, std::process::id()));
    match explorer {
        Some((h, pid)) => host.log(&format!("explorer tray window {h:#x} (pid {pid}); messages are forwarded to it")),
        None if real => host.log("WARNING: no explorer Shell_TrayWnd found; nothing can be forwarded"),
        None => host.log("self-test: private window class, nothing is forwarded, nothing is broadcast"),
    }
    host.log(&format!("output folder {}", opts.out_dir.display()));
    HOST.with(|h| *h.borrow_mut() = Some(host));

    // Put the window above explorer's topmost taskbar in the z-order, so that FindWindow reaches it first.
    // SAFETY: our own window; no activation.
    let placed =
        unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) }.is_ok();
    if opts.show {
        // SAFETY: our own window.
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    }
    with_host(|h| {
        let first = first_tray(&h.class);
        h.log(&format!(
            "SetWindowPos topmost {}; show={}; FindWindow({}) returns {} ({first:#x})",
            if placed { "ok" } else { "failed" },
            opts.show,
            opts.class,
            if first == h.ours { "OUR window" } else { "NOT our window" }
        ));
    });

    if opts.seconds > 0 {
        // SAFETY: a one-shot timer on our window.
        unsafe { SetTimer(Some(hwnd), TIMER_EXIT, opts.seconds.saturating_mul(1000), None) };
    }
    if opts.poke.is_some() {
        // SAFETY: a one-shot timer on our window.
        unsafe { SetTimer(Some(hwnd), TIMER_POKE, opts.poke_delay_ms, None) };
    }
    if opts.selftest {
        let target = raw(hwnd);
        std::thread::spawn(move || selftest_sender(target));
    }
    if real && opts.initial_broadcast {
        let ok = broadcast_taskbar_created();
        with_host(|h| h.log(&format!("TaskbarCreated broadcast {}: apps may add their icons again", if ok { "posted" } else { "failed" })));
    }

    let mut msg = MSG::default();
    // SAFETY: the standard message loop of the window's thread; `msg` outlives the calls.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    with_host(|h| h.summary());
    HOST.with(|h| *h.borrow_mut() = None);
    Ok(())
}

/// `--selftest`: the window code end to end on a private class, with a sender thread. Explorer and the other apps are
/// never contacted (no forward, no broadcast, a window nobody else looks for). Checks the log it wrote.
pub fn selftest() -> Result<(), String> {
    let out_dir = default_out_dir().with_file_name(format!("selftest-{}", std::process::id()));
    let opts = Options {
        class: format!("dbb_tray_selftest_{}", std::process::id()),
        selftest: true,
        poke_delay_ms: 300,
        seconds: 5, // failsafe; the sender closes the window after about a second
        out_dir: out_dir.clone(),
        show: false,
        initial_broadcast: false,
        poke: Some("tray-host".to_owned()),
    };
    run(&opts)?;
    let log = std::fs::read_to_string(out_dir.join("log.txt")).map_err(|e| format!("read log: {e}"))?;
    let png = std::fs::read_dir(&out_dir)
        .map_err(|e| format!("read dir: {e}"))?
        .filter_map(Result::ok)
        .any(|e| e.file_name().to_string_lossy().starts_with("icon-"));
    let checks = [
        ("NIM_ADD logged", log.contains("NIM_ADD app pid=")),
        ("NIM_SETVERSION logged", log.contains("NIM_SETVERSION") && log.contains("setversion=4")),
        ("NIM_MODIFY logged", log.contains("NIM_MODIFY")),
        ("952-byte layout guess flagged", log.contains("layout guessed")),
        ("truncated payload refused", log.contains("not understood: truncated")),
        ("empty payload refused", log.contains("not understood: too short (0 bytes)")),
        ("other dwData logged", log.contains("dwData=0 len=8")),
        ("plain message logged", log.contains("message 0x405")),
        ("poke posted", log.contains("poke: WM_MOUSEMOVE") && log.contains("posted")),
        ("table ends with one icon", log.contains("SUMMARY icon table: 1 icons")),
        ("icon extracted to a PNG", png && log.contains("icon 32x32 ->")),
    ];
    let mut failed = false;
    for (name, ok) in checks {
        println!("  selftest: {name}: {}", if ok { "ok" } else { "FAILED" });
        failed |= !ok;
    }
    if failed {
        return Err(format!("self-test failed; see {}", out_dir.join("log.txt").display()));
    }
    Ok(())
}

/// `--rebroadcast`: only the recovery message, no window.
pub fn rebroadcast() -> bool {
    broadcast_taskbar_created()
}

/// A temp folder for one run: `%TEMP%\dbb-tray-host\<unix seconds>`.
pub fn default_out_dir() -> PathBuf {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    std::env::temp_dir().join("dbb-tray-host").join(secs.to_string())
}
