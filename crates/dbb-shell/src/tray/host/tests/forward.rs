use super::*;
#[cfg(panic = "unwind")]
use std::panic::catch_unwind;

use dbb_win::tray::payload::synth::{build, Spec};
use windows::Win32::UI::WindowsAndMessaging::{
    LoadIconW, SendMessageW, IDI_APPLICATION, WM_CLOSE, WM_ENDSESSION, WM_QUERYENDSESSION,
};

use crate::tray::host::explorer::{explorer_tray_not, taskbar_created};
use crate::tray::host::forward::{
    app_answer, forward_plan, DepthGuard, ForwardPlan, Payload, SendMode, FORWARD_LOG,
    MAX_FORWARD_DEPTH,
};

#[test]
fn a_tray_forward_inside_a_wait_blocks_and_is_shorter_an_app_bar_one_keeps_the_full_time_and_a_deep_one_is_answered_here(
) {
    for p in [Payload::Tray, Payload::Other] {
        assert_eq!(
            forward_plan(0, p),
            ForwardPlan::Send(SendMode {
                block: false,
                timeout_ms: FORWARD_TIMEOUT_MS
            }),
            "{p:?}"
        );
        for depth in [MAX_FORWARD_DEPTH, 3, 100, u32::MAX] {
            assert_eq!(forward_plan(depth, p), ForwardPlan::Answer, "{p:?} {depth}");
        }
    }
    let tray = ForwardPlan::Send(SendMode {
        block: true,
        timeout_ms: NESTED_TIMEOUT_MS,
    });
    assert_eq!(
        forward_plan(1, Payload::Tray),
        tray,
        "from inside the first wait: nothing else is dispatched, and not for long"
    );
    // ABM_NEW / QUERYPOS / SETPOS / GETTASKBARPOS (`dwData` != 1) are not repeated by anyone: no early timeout.
    let bar = ForwardPlan::Send(SendMode {
        block: true,
        timeout_ms: FORWARD_TIMEOUT_MS,
    });
    assert_eq!(forward_plan(1, Payload::Other), bar);
    // (`NESTED_TIMEOUT_MS < FORWARD_TIMEOUT_MS` and `STOP_WAIT` above every wait in a chain are compile-time asserts.)
}

#[test]
fn only_a_shell_notify_icon_call_is_a_tray_payload() {
    assert_eq!(Payload::of_copydata(DW_DATA_TRAY), Payload::Tray);
    for dw in [0, 2, 3, usize::MAX] {
        assert_eq!(Payload::of_copydata(dw), Payload::Other, "{dw}");
    }
}

#[test]
fn the_depth_counts_the_forwards_in_progress_and_gives_them_back() {
    assert_eq!(DepthGuard::depth(), 0);
    let a = DepthGuard::enter();
    assert_eq!(DepthGuard::depth(), 1);
    {
        let _b = DepthGuard::enter();
        assert_eq!(DepthGuard::depth(), 2);
    }
    assert_eq!(DepthGuard::depth(), 1);
    drop(a);
    assert_eq!(DepthGuard::depth(), 0);
    // A panic that unwinds through a forward does not leave the thread deeper than it was (not built with
    // `panic = "abort"`, see `host::tests::window`).
    #[cfg(panic = "unwind")]
    {
        let _ = catch_unwind(|| {
            let _g = DepthGuard::enter();
            panic!("inside a forward");
        });
        assert_eq!(DepthGuard::depth(), 0);
    }
}

/// A message-only window of its own class on its own thread that stands in for explorer's taskbar: it records the
/// messages it gets and, for the first `WM_COPYDATA`, sends one back to the host while the host waits for it (what
/// explorer does when it talks to us in the middle of a call).
pub(super) mod fake_explorer {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        PostThreadMessageW, RegisterClassExW, SendMessageW, UnregisterClassW, HWND_MESSAGE, MSG,
        WM_QUIT, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_POPUP,
    };

    pub static HOST: AtomicIsize = AtomicIsize::new(0);
    pub static COPYDATA: AtomicUsize = AtomicUsize::new(0);
    pub static CLOSES: AtomicUsize = AtomicUsize::new(0);
    pub static RE_ENTER: AtomicBool = AtomicBool::new(false);
    /// Answer every `WM_COPYDATA` with `FALSE` (0).
    pub static FALSE_ANSWER: AtomicBool = AtomicBool::new(false);
    /// Wait this many milliseconds before every answer to a `WM_COPYDATA` (a slow explorer).
    pub static DELAY_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    pub const ANSWER: isize = 42;
    pub const NESTED_ANSWER: isize = 7;

    unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            policy::WM_COPYDATA => {
                let n = COPYDATA.fetch_add(1, Ordering::SeqCst);
                let delay = DELAY_MS.load(Ordering::SeqCst);
                if delay > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(delay));
                }
                if FALSE_ANSWER.load(Ordering::SeqCst) {
                    // Explorer does not hold what the call names.
                    LRESULT(0)
                } else if n == 0 && RE_ENTER.load(Ordering::SeqCst) {
                    // Explorer sends to the host while the host's call waits for this very answer.
                    let bytes = [0u8; 8];
                    let cds = COPYDATASTRUCT {
                        dwData: 0,
                        cbData: bytes.len() as u32,
                        lpData: bytes.as_ptr() as *mut c_void,
                    };
                    // SAFETY: `cds` and `bytes` outlive the call.
                    let r = unsafe {
                        SendMessageW(
                            hwnd_of(HOST.load(Ordering::SeqCst)),
                            policy::WM_COPYDATA,
                            Some(WPARAM(0)),
                            Some(LPARAM(&cds as *const _ as isize)),
                        )
                    };
                    assert_eq!(
                        r.0, NESTED_ANSWER,
                        "the nested call got the nested answer of this window"
                    );
                    LRESULT(ANSWER)
                } else if n == 0 {
                    LRESULT(ANSWER)
                } else {
                    LRESULT(NESTED_ANSWER)
                }
            }
            WM_CLOSE => {
                CLOSES.fetch_add(1, Ordering::SeqCst);
                LRESULT(0)
            }
            // SAFETY: default handling of a message of this window.
            _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
        }
    }

    /// The window on a thread of its own; `stop` ends the thread.
    pub struct Fake {
        pub hwnd: isize,
        thread: Option<std::thread::JoinHandle<()>>,
        tid: u32,
    }

    pub fn start(class: &str) -> Fake {
        COPYDATA.store(0, Ordering::SeqCst);
        CLOSES.store(0, Ordering::SeqCst);
        let class = wide(class);
        let (tx, rx) = mpsc::channel::<(isize, u32)>();
        let thread = std::thread::spawn(move || {
            // SAFETY: a registered class and a window of this thread; the loop is the standard one.
            unsafe {
                let inst = GetModuleHandleW(None).unwrap();
                let wc = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(proc),
                    hInstance: inst.into(),
                    lpszClassName: PCWSTR(class.as_ptr()),
                    ..Default::default()
                };
                assert_ne!(RegisterClassExW(&wc), 0);
                let h = CreateWindowExW(
                    WS_EX_NOACTIVATE,
                    PCWSTR(class.as_ptr()),
                    w!(""),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    Some(HWND_MESSAGE),
                    None,
                    Some(inst.into()),
                    None,
                )
                .unwrap();
                tx.send((raw(h), GetCurrentThreadId())).unwrap();
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    DispatchMessageW(&msg);
                }
                let _ = DestroyWindow(h);
                let _ = UnregisterClassW(PCWSTR(class.as_ptr()), Some(inst.into()));
            }
        });
        let (hwnd, tid) = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the fake explorer's window");
        Fake {
            hwnd,
            thread: Some(thread),
            tid,
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            // SAFETY: a plain post to the thread of the window.
            let _ = unsafe { PostThreadMessageW(self.tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
}

#[test]
fn forwarding_inside_a_forward_is_bounded_and_a_foreign_close_or_end_of_session_does_not_stop_the_host(
) {
    let _one = one_host();
    let fake = fake_explorer::start(&format!("dbb_fake_explorer_{}", std::process::id()));
    FORWARD_LOG
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clear();
    let mut host = spawn(
        3,
        Options {
            forward_to: Some(fake.hwnd),
            ..isolated("forward")
        },
    )
    .expect("a thread");
    let ours = window_of(&host);
    fake_explorer::HOST.store(raw(ours), Ordering::SeqCst);

    nested_forwards_are_bounded(ours, &host);
    explorers_answer_is_the_apps_answer_only_for_what_the_host_does_not_hold(ours);
    an_update_is_adopted_only_when_explorer_holds_the_icon(ours);
    a_foreign_close_goes_to_explorer(ours, &host);
    a_bare_end_of_session_is_not_the_systems(ours);
    a_process_exit_message_is_believed_only_for_a_process_that_ended(ours, &host);
    a_restart_of_explorer_is_noticed(ours, &host);
    the_systems_end_of_session_ends_the_host(ours, &mut host);
}

/// 1. A call is forwarded and explorer's own answer comes back. While the host waits, "explorer" sends to the host:
///    that call is forwarded from inside the wait, blocks, and cannot nest again.
fn nested_forwards_are_bounded(ours: HWND, host: &HostHandle) {
    fake_explorer::RE_ENTER.store(true, Ordering::SeqCst);
    assert_eq!(send_copydata(ours, 0, &[0u8; 8]), fake_explorer::ANSWER);
    let log = FORWARD_LOG
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    assert_eq!(
        log,
        [(0, SendMode { block: false, timeout_ms: FORWARD_TIMEOUT_MS }), (1, SendMode { block: true, timeout_ms: FORWARD_TIMEOUT_MS })],
        "one wait that dispatches, one nested wait that does not (an app bar payload: still the full time)"
    );
    assert_eq!(fake_explorer::COPYDATA.load(Ordering::SeqCst), 2);
    let c = host.counters();
    assert_eq!(
        (
            c.forwards.load(Ordering::Relaxed),
            c.forwards_nested.load(Ordering::Relaxed),
            c.forwards_answered.load(Ordering::Relaxed)
        ),
        (1, 1, 0)
    );
    assert_eq!(DepthGuard::depth(), 0, "the test thread forwards nothing");
}

/// 2. A tray call on an icon the host holds is answered `TRUE` by the host whatever explorer says (it answers 7 here), a
///    repeated add included; a call on an icon the host does not hold gets explorer's answer. Explorer gets every call.
fn explorers_answer_is_the_apps_answer_only_for_what_the_host_does_not_hold(ours: HWND) {
    use dbb_win::tray::payload::{NIF_TIP, NIM_DELETE, NIM_MODIFY};
    fake_explorer::RE_ENTER.store(false, Ordering::SeqCst);
    // SAFETY: a stock icon handle needs no cleanup.
    let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }
        .expect("a stock icon")
        .0 as isize;
    let add = Spec {
        hwnd: raw(ours),
        uid: 3,
        hicon: icon,
        ..Spec::default()
    };
    let before = fake_explorer::COPYDATA.load(Ordering::SeqCst);
    assert_eq!(
        send_copydata(ours, DW_DATA_TRAY, &build(&add)),
        1,
        "an add we took is TRUE, not explorer's FALSE"
    );
    assert_eq!(crate::tray::snapshot().len(), 1, "the icon is held");
    let again = Spec {
        hicon: 0,
        flags: NIF_TIP,
        tip: "again".into(),
        ..add
    };
    assert_eq!(
        send_copydata(ours, DW_DATA_TRAY, &build(&again)),
        1,
        "a repeated add of a held icon is TRUE"
    );
    assert_eq!(crate::tray::snapshot().len(), 1, "still one icon");
    assert_eq!(
        crate::tray::snapshot()[0].tip,
        "again",
        "and the repeated add updated it"
    );
    for (message, uid) in [(NIM_MODIFY, 90), (NIM_DELETE, 91)] {
        let unknown = Spec {
            message,
            uid,
            ..Spec::default()
        };
        assert_eq!(
            send_copydata(ours, DW_DATA_TRAY, &build(&unknown)),
            fake_explorer::NESTED_ANSWER,
            "message {message} of an icon we do not hold: explorer's answer"
        );
    }
    assert_eq!(
        fake_explorer::COPYDATA.load(Ordering::SeqCst) - before,
        4,
        "explorer got every call"
    );
    assert_eq!(crate::tray::snapshot().len(), 1);
}

/// 2b. A `NIM_MODIFY` for an icon the host does not hold (from a window of a live process: ours here) is adopted only when
///     explorer's reply to the same call is `TRUE`: `FALSE` (it holds nothing) leaves no ghost icon, and neither does an
///     update that comes after the app's own delete.
fn an_update_is_adopted_only_when_explorer_holds_the_icon(ours: HWND) {
    use dbb_win::tray::payload::{NIM_DELETE, NIM_MODIFY};
    // SAFETY: a stock icon handle needs no cleanup.
    let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }
        .expect("a stock icon")
        .0 as isize;
    let call = |message, uid| Spec {
        message,
        hwnd: raw(ours),
        uid,
        hicon: icon,
        ..Spec::default()
    };
    let held = crate::tray::snapshot().len();
    let send = |message, uid| send_copydata(ours, DW_DATA_TRAY, &build(&call(message, uid)));

    // Explorer says FALSE: the update is explorer's and ours is not a held icon; the app is told explorer's answer.
    fake_explorer::FALSE_ANSWER.store(true, Ordering::SeqCst);
    assert_eq!(send(NIM_MODIFY, 60), 0, "explorer's FALSE reaches the app");
    assert_eq!(crate::tray::snapshot().len(), held, "no ghost icon");
    fake_explorer::FALSE_ANSWER.store(false, Ordering::SeqCst);

    // Explorer holds it: the update comes to us as an add; the app is told TRUE.
    assert_eq!(send(NIM_MODIFY, 60), 1, "a held icon is answered TRUE");
    assert_eq!(crate::tray::snapshot().len(), held + 1, "adopted");

    // The app deletes it, and a late update (explorer still says TRUE) does not bring it back.
    send(NIM_DELETE, 60);
    assert_eq!(crate::tray::snapshot().len(), held, "deleted");
    assert_eq!(
        send(NIM_MODIFY, 60),
        fake_explorer::NESTED_ANSWER,
        "explorer's answer: the icon is not ours"
    );
    assert_eq!(
        crate::tray::snapshot().len(),
        held,
        "no ghost after a delete"
    );
}

#[test]
fn what_the_app_is_told_is_ours_for_a_held_icon_and_explorers_for_the_rest() {
    use windows::Win32::Foundation::LRESULT;
    let explorer_false = Some(LRESULT(0));
    assert_eq!(app_answer(true, explorer_false), LRESULT(1));
    assert_eq!(app_answer(true, Some(LRESULT(42))), LRESULT(1));
    assert_eq!(app_answer(false, explorer_false), LRESULT(0));
    assert_eq!(app_answer(false, Some(LRESULT(42))), LRESULT(42));
    assert_eq!(app_answer(true, None), LRESULT(1));
    assert_eq!(app_answer(false, None), LRESULT(0));
}

/// 3. A WM_CLOSE from another program goes to explorer; the host stays.
fn a_foreign_close_goes_to_explorer(ours: HWND, host: &HostHandle) {
    // SAFETY: a plain send to a window of another thread.
    unsafe { SendMessageW(ours, WM_CLOSE, Some(WPARAM(0)), Some(LPARAM(0))) };
    assert_eq!(
        fake_explorer::CLOSES.load(Ordering::SeqCst),
        1,
        "explorer got the close"
    );
    // SAFETY: a plain query.
    assert!(
        unsafe { IsWindow(Some(ours)) }.as_bool(),
        "the host did not obey it"
    );
    assert_eq!(host.counters().foreign_close.load(Ordering::Relaxed), 1);
    assert_eq!(crate::tray::snapshot().len(), 1);
}

/// 4. A bare WM_ENDSESSION is not the session ending; one after WM_QUERYENDSESSION is, and then the thread ends. A
///    cancelled end (wParam 0) takes the question back.
fn a_bare_end_of_session_is_not_the_systems(ours: HWND) {
    // SAFETY: plain sends to a window of another thread.
    unsafe {
        SendMessageW(ours, WM_ENDSESSION, Some(WPARAM(1)), Some(LPARAM(0)));
        assert!(
            IsWindow(Some(ours)).as_bool(),
            "no WM_QUERYENDSESSION came before"
        );
        assert_eq!(
            SendMessageW(ours, WM_QUERYENDSESSION, Some(WPARAM(0)), Some(LPARAM(0))).0,
            1
        );
        SendMessageW(ours, WM_ENDSESSION, Some(WPARAM(0)), Some(LPARAM(0)));
        SendMessageW(ours, WM_ENDSESSION, Some(WPARAM(1)), Some(LPARAM(0)));
        assert!(
            IsWindow(Some(ours)).as_bool(),
            "the end was cancelled: a later bare WM_ENDSESSION is not the system's"
        );
    }
}

/// 5. A message that says a process ended is believed only for a process that did: this one lives on.
fn a_process_exit_message_is_believed_only_for_a_process_that_ended(ours: HWND, host: &HostHandle) {
    // SAFETY: a plain send to a window of another thread.
    unsafe {
        SendMessageW(
            ours,
            WM_APP_PROCESS_EXIT,
            Some(WPARAM(std::process::id() as usize)),
            Some(LPARAM(0)),
        )
    };
    assert_eq!(
        host.counters().false_process_exit.load(Ordering::Relaxed),
        1
    );
    assert_eq!(
        crate::tray::snapshot().len(),
        1,
        "the icon of a live process stays"
    );
    // The same for a pid the host never waited on.
    // SAFETY: as above.
    unsafe { SendMessageW(ours, WM_APP_PROCESS_EXIT, Some(WPARAM(1)), Some(LPARAM(0))) };
    assert_eq!(
        host.counters().false_process_exit.load(Ordering::Relaxed),
        2
    );
}

/// 6. TaskbarCreated (explorer restarted): the host notices (and, being isolated, does nothing else).
fn a_restart_of_explorer_is_noticed(ours: HWND, host: &HostHandle) {
    let tc = taskbar_created();
    // SAFETY: a plain send of a registered message.
    unsafe { SendMessageW(ours, tc, Some(WPARAM(0)), Some(LPARAM(0))) };
    assert_eq!(host.counters().restarts.load(Ordering::Relaxed), 1);
    assert!(unsafe { IsWindow(Some(ours)) }.as_bool());
}

/// 7. The system's session end does end it: query first, then end.
fn the_systems_end_of_session_ends_the_host(ours: HWND, host: &mut HostHandle) {
    // SAFETY: plain sends to a window of another thread.
    unsafe {
        assert_eq!(
            SendMessageW(ours, WM_QUERYENDSESSION, Some(WPARAM(0)), Some(LPARAM(0))).0,
            1
        );
        SendMessageW(ours, WM_ENDSESSION, Some(WPARAM(1)), Some(LPARAM(0)));
    }
    assert!(
        host.wait(Duration::from_secs(5)),
        "the thread ended with the session"
    );
    // SAFETY: a plain query.
    assert!(!unsafe { IsWindow(Some(ours)) }.as_bool());
    assert_eq!(crate::tray::visible_count(), 0);
}

#[test]
fn explorers_window_is_never_ours() {
    assert_eq!(explorer_tray_not(Some(0x20), 0x10), Some(0x20));
    assert_eq!(
        explorer_tray_not(Some(0x10), 0x10),
        None,
        "our own window is not the one to forward to"
    );
    assert_eq!(
        explorer_tray_not(None, 0x10),
        None,
        "explorer is restarting: nothing to forward to yet"
    );
}
