//! `layout-probe watch`: prints every K1/K2/K3/K8 signal with a timestamp and the foreground's layout read
//! right after it, until Ctrl+C. Listens only; no window is shown, no input sent, no foreground taken.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyWindow, PostThreadMessageW,
    RegisterClassW, RegisterShellHookWindow, RegisterWindowMessageW, EVENT_SYSTEM_FOREGROUND,
    HSHELL_LANGUAGE, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_INPUTLANGCHANGE,
    WM_INPUTLANGCHANGEREQUEST, WM_QUIT, WM_SETTINGCHANGE, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::list::{self, Entry};
use crate::{names, pump, read, sink};

/// `SPI_SETTHREADLOCALINPUTSETTINGS` and its getter: the K8 values of `WM_SETTINGCHANGE`'s `wParam`.
const SPI_SET_LOCAL: usize = 0x104F;
const SPI_GET_LOCAL: usize = 0x104E;

#[derive(Clone, Copy)]
pub enum Signal {
    ShellLanguage,
    TsfSetFocus,
    TsfItemChange,
    TsfOther,
    InputLangChange,
    InputLangChangeRequest,
    SettingChange,
    Foreground,
    ShellOther,
}

const LABELS: [&str; 9] = [
    "K1 HSHELL_LANGUAGE",
    "K2 OnSetFocus",
    "K2 OnThreadItemChange",
    "K2 other sink calls",
    "K3 WM_INPUTLANGCHANGE",
    "WM_INPUTLANGCHANGEREQUEST",
    "K8 WM_SETTINGCHANGE (printed ones)",
    "foreground changes",
    "other shell hook codes (not printed)",
];

static COUNTS: [AtomicU32; 9] = [const { AtomicU32::new(0) }; 9];
static SHELLHOOK_MSG: AtomicU32 = AtomicU32::new(0);
static MAIN_THREAD: AtomicU32 = AtomicU32::new(0);
static ENTRIES: OnceLock<Vec<Entry>> = OnceLock::new();

fn entries() -> &'static [Entry] {
    ENTRIES.get().map(Vec::as_slice).unwrap_or(&[])
}

fn count(s: Signal) {
    COUNTS[s as usize].fetch_add(1, Ordering::Relaxed);
}

/// Counts a signal, prints it, and prints the foreground's layout read right after.
pub fn signal(s: Signal, text: &str) {
    count(s);
    say!("{text}");
    read::print_foreground(entries(), "signal");
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let shell = SHELLHOOK_MSG.load(Ordering::Relaxed);
    if shell != 0 && msg == shell {
        on_shell(wp.0, lp.0);
        return LRESULT(0);
    }
    match msg {
        WM_INPUTLANGCHANGE => signal(
            Signal::InputLangChange,
            &format!(
                "K3 WM_INPUTLANGCHANGE charset {:#x} hkl {:#010x}",
                wp.0, lp.0
            ),
        ),
        WM_INPUTLANGCHANGEREQUEST => signal(
            Signal::InputLangChangeRequest,
            &format!(
                "WM_INPUTLANGCHANGEREQUEST flags {:#x} hkl {:#010x}",
                wp.0, lp.0
            ),
        ),
        WM_SETTINGCHANGE => on_setting(wp.0, lp.0),
        _ => {}
    }
    // SAFETY: default handling of a message of our own window.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn on_shell(code: usize, lparam: isize) {
    if code == HSHELL_LANGUAGE as usize {
        signal(
            Signal::ShellLanguage,
            &format!(
                "K1 HSHELL_LANGUAGE hkl {lparam:#010x} ({})",
                names::code((lparam & 0xFFFF) as u16)
            ),
        );
    } else {
        count(Signal::ShellOther);
    }
}

/// Prints the settings broadcasts that can concern input; counts the rest silently.
fn on_setting(wp: usize, lp: isize) {
    let text = if lp == 0 {
        String::new()
    } else {
        // SAFETY: for `WM_SETTINGCHANGE`, a non-zero lParam points at a NUL terminated string.
        unsafe { PCWSTR(lp as *const u16).to_string() }.unwrap_or_default()
    };
    let lower = text.to_lowercase();
    let k8 = wp == SPI_SET_LOCAL || wp == SPI_GET_LOCAL;
    let related = ["intl", "keyboard", "language", "input"]
        .iter()
        .any(|k| lower.contains(k));
    if k8 || related {
        let tag = if k8 {
            " <- K8 (per-window input setting)"
        } else {
            ""
        };
        signal(
            Signal::SettingChange,
            &format!("WM_SETTINGCHANGE wParam {wp:#x} lParam {text:?}{tag}"),
        );
        if k8 {
            say!("  per-window mode now: {:?}", read::per_window_mode());
        }
    }
}

unsafe extern "system" fn on_foreground(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != 0 {
        return;
    }
    count(Signal::Foreground);
    match read::read(hwnd) {
        Some(r) => say!("foreground changed: {}", read::describe(&r, entries())),
        None => say!("foreground changed: {:#x} unreadable", hwnd.0 as isize),
    }
}

unsafe extern "system" fn on_ctrl(_kind: u32) -> BOOL {
    // SAFETY: posts WM_QUIT to the main thread's queue.
    let _ = unsafe {
        PostThreadMessageW(
            MAIN_THREAD.load(Ordering::Relaxed),
            WM_QUIT,
            WPARAM(0),
            LPARAM(0),
        )
    };
    BOOL(1)
}

fn create_window() -> Result<HWND, String> {
    // SAFETY: registers a class and creates a window that is never shown; all pointers outlive the calls.
    unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            lpszClassName: w!("layout-probe-hidden"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err("RegisterClassW failed".into());
        }
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("layout-probe-hidden"),
            w!("layout-probe"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW: {e}"))
    }
}

pub fn run() -> Result<(), String> {
    list::init_sta()?;
    let all = list::enumerate().unwrap_or_default();
    say!(
        "list: {} entries; input mode {:?} (Some(true) = per window)",
        all.len(),
        read::per_window_mode()
    );
    for (i, e) in all.iter().enumerate() {
        say!("  #{i} {}", list::short(e));
    }
    let _ = ENTRIES.set(all);
    // SAFETY: thread id of this thread.
    MAIN_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
    let hwnd = create_window()?;
    // SAFETY: registers a message name and our own window as shell hook window.
    let ok = unsafe {
        SHELLHOOK_MSG.store(RegisterWindowMessageW(w!("SHELLHOOK")), Ordering::Relaxed);
        RegisterShellHookWindow(hwnd).as_bool()
    };
    say!(
        "RegisterShellHookWindow: {}",
        if ok { "ok" } else { "FAILED" }
    );
    // SAFETY: out-of-context hook, delivered through this thread's message loop.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    let advice = match sink::advise(hwnd) {
        Ok(a) => {
            say!("TSF language bar sink advised");
            Some(a)
        }
        Err(e) => {
            say!("TSF sink NOT advised: {e}");
            None
        }
    };
    // SAFETY: a plain console handler.
    let _ = unsafe { SetConsoleCtrlHandler(Some(on_ctrl), true) };
    say!("listening: switch layouts in other apps (Alt+Shift, Win+Ctrl+Space); Ctrl+C ends");
    read::print_foreground(entries(), "start");
    pump::run_until_quit();
    cleanup(hwnd, hook, advice);
    summary();
    Ok(())
}

fn cleanup(hwnd: HWND, hook: HWINEVENTHOOK, advice: Option<sink::Advice>) {
    if let Some(a) = advice {
        a.unadvise();
    }
    // SAFETY: undoes what `run` set up, on the same thread.
    unsafe {
        let _ = UnhookWinEvent(hook);
        let _ = DeregisterShellHookWindow(hwnd);
        let _ = DestroyWindow(hwnd);
    }
}

fn summary() {
    say!("--- signal counts ---");
    for (label, n) in LABELS.iter().zip(&COUNTS) {
        say!("  {label}: {}", n.load(Ordering::Relaxed));
    }
}
