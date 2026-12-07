use super::*;
use std::sync::atomic::{AtomicIsize, AtomicU32};
use std::sync::{mpsc, Mutex, MutexGuard};
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    PostThreadMessageW, RegisterClassExW, UnregisterClassW, MSG, WM_NULL, WM_QUIT, WNDCLASSEXW,
};

/// The hook's statics (the cached observer, the breaker) are the process's: the tests that touch them run one at a time.
static ONE: Mutex<()> = Mutex::new(());

fn one() -> MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(|p| p.into_inner())
}

fn call(code: i32, cwp: Option<&CWPRETSTRUCT>) -> LRESULT {
    let lparam = LPARAM(cwp.map_or(0, |c| c as *const CWPRETSTRUCT as isize));
    // SAFETY: `lparam` is null or the address of a live `CWPRETSTRUCT`, as the system passes it.
    unsafe { dbb_tray_hook(code, WPARAM(0), lparam) }
}

fn copydata_to(window: HWND, data: &COPYDATASTRUCT) -> CWPRETSTRUCT {
    CWPRETSTRUCT {
        lResult: LRESULT(1),
        lParam: LPARAM(data as *const COPYDATASTRUCT as isize),
        wParam: WPARAM(0),
        message: WM_COPYDATA,
        hwnd: window,
    }
}

#[test]
fn the_observer_class_is_ascii_and_ends_with_one_nul() {
    assert_eq!(OBSERVER_CLASS_W.len(), OBSERVER_CLASS.len() + 1);
    assert_eq!(OBSERVER_CLASS_W.last(), Some(&0));
    let text = OBSERVER_CLASS_W
        .iter()
        .take_while(|u| **u != 0)
        .map(|u| u8::try_from(*u).unwrap() as char)
        .collect::<String>();
    assert_eq!(text, OBSERVER_CLASS);
}

#[test]
fn the_hook_always_hands_on_and_never_faults_on_what_it_does_not_report() {
    let _one = one();
    OBSERVER.store(0, Ordering::Relaxed);
    // Nothing is hooked here, so `CallNextHookEx` answers 0 whatever the call is: what matters is that every path returns.
    assert_eq!(
        call(-1, None).0,
        0,
        "a negative code is passed on untouched"
    );
    assert_eq!(call(0, None).0, 0, "a null CWPRETSTRUCT is refused");
    let other = CWPRETSTRUCT {
        lResult: LRESULT(0),
        lParam: LPARAM(0),
        wParam: WPARAM(0),
        message: WM_NULL,
        hwnd: HWND::default(),
    };
    assert_eq!(call(0, Some(&other)).0, 0, "another message");
    let none = CWPRETSTRUCT {
        lParam: LPARAM(0),
        ..copydata_to(HWND::default(), &COPYDATASTRUCT::default())
    };
    assert_eq!(
        call(0, Some(&none)).0,
        0,
        "a WM_COPYDATA without its struct"
    );
    // A `WM_COPYDATA` to a window that is no tray window is stopped by the class check before its `lParam` is read as a
    // pointer: this one is garbage and must not be touched.
    let garbage = CWPRETSTRUCT {
        lParam: LPARAM(0x10),
        ..copydata_to(HWND::default(), &COPYDATASTRUCT::default())
    };
    assert_eq!(call(0, Some(&garbage)).0, 0, "not a tray window");
    assert_eq!(
        OBSERVER.load(Ordering::Relaxed),
        0,
        "no observer was looked up for any of them"
    );
}

// --- a window of the observer's class, on a thread of its own ------------------------------------------------------------

/// What the stand-in observer's window procedure saw.
static SEEN: AtomicU32 = AtomicU32::new(0);
/// Milliseconds the stand-in waits before it answers (a hung dbb).
static STALL_MS: AtomicU32 = AtomicU32::new(0);
/// The `wParam` of the last report: explorer's answer to the call.
static LAST_WP: AtomicIsize = AtomicIsize::new(-1);

unsafe extern "system" fn stand_in(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA {
        LAST_WP.store(wp.0 as isize, Ordering::SeqCst);
        SEEN.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(u64::from(
            STALL_MS.load(Ordering::SeqCst),
        )));
        return LRESULT(1);
    }
    // SAFETY: default handling of a message of our own window.
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

/// A message-only window of `class` on its own thread; dropped: the window is destroyed.
struct Win {
    hwnd: HWND,
    tid: u32,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Win {
    fn new(class: PCWSTR) -> Self {
        let class = class.0 as usize;
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let class = PCWSTR(class as *const u16);
            // SAFETY: the class and the window belong to this thread, which pumps them until `WM_QUIT`.
            unsafe {
                let inst = GetModuleHandleW(None).unwrap();
                let wc = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(stand_in),
                    hInstance: inst.into(),
                    lpszClassName: class,
                    ..Default::default()
                };
                assert_ne!(RegisterClassExW(&wc), 0, "the class");
                let hwnd = CreateWindowExW(
                    Default::default(),
                    class,
                    PCWSTR::null(),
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
                tx.send((hwnd.0 as usize, GetCurrentThreadId())).unwrap();
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    DispatchMessageW(&msg);
                }
                let _ = DestroyWindow(hwnd);
                let _ = UnregisterClassW(class, Some(inst.into()));
            }
        });
        let (hwnd, tid) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        Self {
            hwnd: HWND(hwnd as *mut c_void),
            tid,
            thread: Some(thread),
        }
    }
}

impl Drop for Win {
    fn drop(&mut self) {
        // SAFETY: a plain post to a thread id.
        let _ = unsafe { PostThreadMessageW(self.tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn observer_class() -> PCWSTR {
    PCWSTR(OBSERVER_CLASS_W.as_ptr())
}

fn tray_call(to: HWND, bytes: &[u8]) -> LRESULT {
    let cds = COPYDATASTRUCT {
        dwData: 1,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut c_void,
    };
    call(0, Some(&copydata_to(to, &cds)))
}

#[test]
fn this_process_is_trusted_by_itself_and_a_handle_that_is_no_window_is_not() {
    // SAFETY: plain calls.
    unsafe {
        let own = trust::own_rid().expect("the integrity level of the test process");
        assert!(own >= 0x1000, "a real level, not 0: {own:#x}");
        let win = Win::new(w!("dbb_trayhook_test_trust"));
        assert_eq!(trust::window_rid(win.hwnd), Some(own));
        assert!(trust::owner_is_trusted(win.hwnd));
        assert!(!trust::owner_is_trusted(HWND::default()));
        assert!(!trust::owner_is_trusted(HWND(0x7FFF_FFF0 as *mut c_void)));
        assert!(trust::has_class(win.hwnd, "dbb_trayhook_test_trust"));
        assert!(!trust::has_class(win.hwnd, "dbb_trayhook_test"));
        assert!(!trust::has_class(
            HWND::default(),
            "dbb_trayhook_test_trust"
        ));
    }
}

#[test]
fn the_observer_is_found_by_class_cached_and_forgotten_when_its_window_goes() {
    let _one = one();
    OBSERVER.store(0, Ordering::Relaxed);
    // SAFETY: plain calls.
    unsafe {
        assert!(observer().is_none(), "no window of the class yet");
        let win = Win::new(observer_class());
        assert_eq!(observer(), Some(win.hwnd), "found (and trusted: ours)");
        assert_eq!(OBSERVER.load(Ordering::Relaxed), win.hwnd.0 as isize);
        assert_eq!(observer(), Some(win.hwnd), "the cached one");
        drop(win);
        assert!(observer().is_none(), "its window is gone: not cached");
        assert_eq!(OBSERVER.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn a_send_that_times_out_stops_the_hook_for_a_while_and_a_good_one_does_not() {
    let _one = one();
    OBSERVER.store(0, Ordering::Relaxed);
    PAUSED_UNTIL.store(0, Ordering::Relaxed);
    SEEN.store(0, Ordering::SeqCst);
    STALL_MS.store(0, Ordering::SeqCst);
    let observer = Win::new(observer_class());
    let tray = Win::new(w!("Shell_TrayWnd"));
    let bytes = [7u8; 16];

    tray_call(tray.hwnd, &bytes);
    tray_call(tray.hwnd, &bytes);
    assert_eq!(SEEN.load(Ordering::SeqCst), 2, "answered: every call goes");
    assert_eq!(PAUSED_UNTIL.load(Ordering::Relaxed), 0);

    // The observer stalls for longer than the timeout: this call is lost, and the next ones are not even sent.
    STALL_MS.store(SEND_TIMEOUT_MS * 4, Ordering::SeqCst);
    let before = std::time::Instant::now();
    tray_call(tray.hwnd, &bytes);
    let waited = before.elapsed();
    assert!(
        waited < Duration::from_millis(u64::from(SEND_TIMEOUT_MS) * 3),
        "explorer's thread waited {waited:?}, the timeout is {SEND_TIMEOUT_MS} ms"
    );
    let until = PAUSED_UNTIL.load(Ordering::Relaxed);
    assert_ne!(until, 0, "the breaker is open");
    let asked = SEEN.load(Ordering::SeqCst);
    let before = std::time::Instant::now();
    for _ in 0..50 {
        tray_call(tray.hwnd, &bytes);
    }
    assert!(
        before.elapsed() < Duration::from_millis(u64::from(SEND_TIMEOUT_MS)),
        "50 calls while the breaker is open take no waiting at all"
    );
    assert_eq!(
        SEEN.load(Ordering::SeqCst),
        asked,
        "nothing was sent while it is open"
    );

    // Past the deadline the next call is sent again (the observer is fast again).
    // (The observer is still busy with the stalled call; it is fast again once that one is over.)
    std::thread::sleep(Duration::from_millis(u64::from(SEND_TIMEOUT_MS) * 6));
    STALL_MS.store(0, Ordering::SeqCst);
    PAUSED_UNTIL.store(1, Ordering::Relaxed);
    tray_call(tray.hwnd, &bytes);
    assert_eq!(SEEN.load(Ordering::SeqCst), asked + 1);
    assert_eq!(PAUSED_UNTIL.load(Ordering::Relaxed), 1, "and it stays shut");
    drop((tray, observer));
    PAUSED_UNTIL.store(0, Ordering::Relaxed);
    OBSERVER.store(0, Ordering::Relaxed);
}

#[test]
fn only_a_tray_call_with_data_is_sent_and_explorers_answer_goes_along() {
    let _one = one();
    OBSERVER.store(0, Ordering::Relaxed);
    PAUSED_UNTIL.store(0, Ordering::Relaxed);
    SEEN.store(0, Ordering::SeqCst);
    STALL_MS.store(0, Ordering::SeqCst);
    let _observer = Win::new(observer_class());
    let tray = Win::new(w!("Shell_TrayWnd"));
    let other = Win::new(w!("dbb_trayhook_test_other"));
    let bytes = [0u8; 8];
    // A call to a window that is not the tray window, and the shapes `wants_copydata` refuses, are not sent.
    tray_call(other.hwnd, &bytes);
    for (dw, size, data) in [
        (0usize, 8u32, bytes.as_ptr()),
        (2, 8, bytes.as_ptr()),
        (1, 0, bytes.as_ptr()),
        (1, 8, core::ptr::null()),
        (1, filter::MAX_PAYLOAD + 1, bytes.as_ptr()),
    ] {
        let cds = COPYDATASTRUCT {
            dwData: dw,
            cbData: size,
            lpData: data as *mut c_void,
        };
        call(0, Some(&copydata_to(tray.hwnd, &cds)));
    }
    assert_eq!(SEEN.load(Ordering::SeqCst), 0, "none of them was sent");
    tray_call(tray.hwnd, &bytes);
    assert_eq!(SEEN.load(Ordering::SeqCst), 1, "a tray call was");
    assert_eq!(LAST_WP.load(Ordering::SeqCst), 1, "explorer answered TRUE");
    let cds = COPYDATASTRUCT {
        dwData: 1,
        cbData: 8,
        lpData: bytes.as_ptr() as *mut c_void,
    };
    let refused = CWPRETSTRUCT {
        lResult: LRESULT(0),
        ..copydata_to(tray.hwnd, &cds)
    };
    call(0, Some(&refused));
    assert_eq!(LAST_WP.load(Ordering::SeqCst), 0, "explorer answered FALSE");
    OBSERVER.store(0, Ordering::Relaxed);
}
