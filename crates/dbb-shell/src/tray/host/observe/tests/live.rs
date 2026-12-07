//! The observer end to end, in this process, with the built DLL and no explorer (`#[ignore]`: it needs
//! `cargo build -p dbb-trayhook` first, and no dbb-shell may run, since the hook finds the observer window by its class):
//!
//! ```text
//! cargo build -p dbb-trayhook
//! cargo test -p dbb-shell observe::tests::live -- --ignored
//! ```
//!
//! A thread of this test owns a **message-only** window of class `Shell_TrayWnd` (`FindWindow` never returns a message-only
//! window, so no app's call can reach it), an isolated host hooks **that** thread with the DLL, and the test sends it
//! `Shell_NotifyIcon` payloads the way an app would. Nothing is sent to explorer, nothing touches the desktop.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use dbb_win::tray::payload::synth::{build, Spec};
use dbb_win::tray::payload::{NIM_ADD, NIM_MODIFY};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowExW, GetMessageW,
    LoadIconW, PostThreadMessageW, RegisterClassExW, SendMessageW, UnregisterClassW, HWND_MESSAGE,
    IDI_APPLICATION, MSG, WM_COPYDATA, WM_QUIT, WNDCLASSEXW,
};

use crate::tray::host::observe::push_forward;
use crate::tray::host::tests::{isolated, one_host, window_of};
use crate::tray::host::{spawn, Options};

/// Calls the fake tray window received (explorer's own handling stands in as "answer 1").
static RECEIVED: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn fake_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA {
        RECEIVED.fetch_add(1, Ordering::SeqCst);
        return LRESULT(1);
    }
    // SAFETY: default handling of a message of our own window.
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

/// A thread with a message-only window of class `Shell_TrayWnd`: what the hook is put on.
struct FakeTray {
    hwnd: isize,
    tid: u32,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl FakeTray {
    fn start() -> Self {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            // SAFETY: no arguments.
            let inst = unsafe { GetModuleHandleW(None) }.unwrap();
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(fake_proc),
                hInstance: inst.into(),
                lpszClassName: w!("Shell_TrayWnd"),
                ..Default::default()
            };
            // SAFETY: the class and the window belong to this thread, which pumps them until `WM_QUIT`.
            unsafe {
                assert_ne!(RegisterClassExW(&wc), 0, "the class");
                let hwnd = CreateWindowExW(
                    Default::default(),
                    w!("Shell_TrayWnd"),
                    w!(""),
                    Default::default(),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    Some(inst.into()),
                    None,
                )
                .unwrap();
                tx.send((hwnd.0 as isize, GetCurrentThreadId())).unwrap();
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    DispatchMessageW(&msg);
                }
                let _ = DestroyWindow(hwnd);
                let _ = UnregisterClassW(w!("Shell_TrayWnd"), Some(inst.into()));
            }
        });
        let (hwnd, tid) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        Self {
            hwnd,
            tid,
            thread: Some(thread),
        }
    }

    /// Sends `bytes` as an app's `Shell_NotifyIcon` call; the answer is the fake window's.
    fn send(&self, bytes: &[u8]) -> isize {
        let cds = copydata(bytes);
        // SAFETY: `cds` and `bytes` outlive the call, which returns after the window procedure (and the hook before it) ran.
        unsafe {
            SendMessageW(
                HWND(self.hwnd as *mut _),
                WM_COPYDATA,
                Some(WPARAM(0x1234)),
                Some(LPARAM(&cds as *const _ as isize)),
            )
        }
        .0
    }
}

impl Drop for FakeTray {
    fn drop(&mut self) {
        // SAFETY: a plain post to a thread id.
        let _ = unsafe { PostThreadMessageW(self.tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn copydata(bytes: &[u8]) -> COPYDATASTRUCT {
    COPYDATASTRUCT {
        dwData: 1,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut _,
    }
}

/// The DLL `cargo build -p dbb-trayhook` made: in the profile folder above the test exe.
fn built_dll() -> std::path::PathBuf {
    let exe = std::env::current_exe().unwrap();
    let profile = exe
        .ancestors()
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n == "debug" || n == "release")
        })
        .expect("the profile folder above the test exe");
    let dll = profile.join("dbb_trayhook.dll");
    assert!(
        dll.is_file(),
        "run `cargo build -p dbb-trayhook` first: {} is missing",
        dll.display()
    );
    dll
}

fn observer_window() -> Option<HWND> {
    let class: Vec<u16> = dbb_trayhook::OBSERVER_CLASS
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: a NUL-terminated class name.
    unsafe {
        FindWindowExW(
            Some(HWND_MESSAGE),
            None,
            windows::core::PCWSTR(class.as_ptr()),
            windows::core::PCWSTR::null(),
        )
    }
    .ok()
}

/// Waits (a few milliseconds at a time, five seconds at most) until `done` holds.
fn until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "needs the built dbb_trayhook.dll and no running dbb-shell; see the module's header"]
fn a_call_explorer_received_reaches_the_model_through_the_hook_and_our_own_forwards_do_not() {
    assert!(
        observer_window().is_none(),
        "a window of class {} exists: stop dbb-shell first (the hook would report to it)",
        dbb_trayhook::OBSERVER_CLASS
    );
    let dll = built_dll();
    let cache = std::env::temp_dir().join(format!("dbb-observe-live-{}", std::process::id()));
    let _one = one_host();
    let tray = FakeTray::start();
    let mut host = spawn(
        1,
        Options {
            observe_thread: Some(tray.tid),
            observe_dll: Some(dll),
            observe_cache: Some(cache.clone()),
            ..isolated("observe_live")
        },
    )
    .expect("a thread");
    let ours = window_of(&host);
    until("the hook is installed", || {
        host.counters().hook_installs.load(Ordering::SeqCst) == 1
    });
    assert!(observer_window().is_some(), "the observer's window exists");

    // SAFETY: a stock icon handle needs no cleanup.
    let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap().0 as isize;
    let spec = |message, uid| Spec {
        message,
        hwnd: ours.0 as isize,
        uid,
        hicon: icon,
        tip: format!("live {uid}"),
        ..Spec::default()
    };
    let held = |uid: u32| crate::tray::snapshot().iter().any(|i| i.uid == uid);

    // 1. An add that explorer received: held, with its picture read while the sender waited.
    assert_eq!(
        tray.send(&build(&spec(NIM_ADD, 1))),
        1,
        "the call still reaches the window"
    );
    until("the add is in the model", || held(1));
    let view = crate::tray::snapshot()
        .into_iter()
        .find(|i| i.uid == 1)
        .unwrap();
    assert_eq!(view.tip, "live 1");
    assert!(view.image.is_some(), "the picture was read");

    // 2. An update of an icon we never saw (its add went to explorer before us): taken as an add.
    tray.send(&build(&spec(NIM_MODIFY, 5)));
    until("the update is adopted", || held(5));

    // 3. Our own forward: the host pushes the bytes before it sends them to explorer; the report of that call is dropped.
    let own = build(&spec(NIM_ADD, 2));
    let cds = copydata(&own);
    let guard = push_forward(LPARAM(&cds as *const _ as isize)).expect("a tray call");
    let observed = host.counters().observed.load(Ordering::SeqCst);
    tray.send(&own);
    assert_eq!(host.counters().own_dropped.load(Ordering::SeqCst), 1);
    drop(guard);
    // The report was answered before `send` returned, and a dropped one posts nothing.
    std::thread::sleep(Duration::from_millis(100));
    assert!(!held(2), "our own forward is not an app's call");
    assert_eq!(host.counters().observed.load(Ordering::SeqCst), observed);
    tray.send(&own);
    until(
        "the same bytes are an app's call once the forward is over",
        || held(2),
    );

    // 4. The stop removes the hook and the window: a call after it is not reported.
    host.close();
    assert!(host.wait(Duration::from_secs(5)), "the thread ended");
    assert!(observer_window().is_none(), "the observer's window is gone");
    let after = host.counters().observed.load(Ordering::SeqCst);
    assert_eq!(tray.send(&build(&spec(NIM_ADD, 3))), 1);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        host.counters().observed.load(Ordering::SeqCst),
        after,
        "no hook any more"
    );
    assert_eq!(
        RECEIVED.load(Ordering::SeqCst),
        5,
        "every call reached the window, hooked or not"
    );
    let _ = std::fs::remove_dir_all(cache);
}
