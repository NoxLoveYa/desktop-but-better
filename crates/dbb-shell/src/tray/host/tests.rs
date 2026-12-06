use super::*;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, MutexGuard};

/// The host's window, model and a few statics belong to the one host a process runs: the tests that make a window run one
/// at a time.
static ONE_HOST: Mutex<()> = Mutex::new(());

fn one_host() -> MutexGuard<'static, ()> {
    ONE_HOST.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Default)]
struct Fake {
    log: Vec<&'static str>,
    fail_create: bool,
    panic_in_pump: bool,
    cancelled: bool,
}

impl Steps for Fake {
    fn create(&mut self) -> Result<(), String> {
        self.log.push("create");
        if self.fail_create {
            Err("no window".into())
        } else {
            Ok(())
        }
    }
    fn cancelled(&self) -> bool {
        self.cancelled
    }
    fn ready(&mut self) {
        self.log.push("ready");
    }
    fn raise(&mut self) {
        self.log.push("raise");
    }
    fn broadcast(&mut self) {
        self.log.push("broadcast");
    }
    fn pump(&mut self) {
        self.log.push("pump");
        if self.panic_in_pump {
            panic!("the host thread panicked");
        }
    }
    fn destroy(&mut self) {
        self.log.push("destroy");
    }
}

#[test]
fn a_host_creates_announces_raises_and_tells_the_apps_then_undoes_it_in_that_order() {
    let mut f = Fake::default();
    run_steps(&mut f).unwrap();
    // The UI and the guard know the window before the apps are told, and it is gone before they are told again.
    assert_eq!(
        f.log,
        [
            "create",
            "ready",
            "raise",
            "broadcast",
            "pump",
            "destroy",
            "broadcast"
        ]
    );
}

#[test]
fn a_host_that_could_not_make_its_window_broadcasts_nothing() {
    let mut f = Fake {
        fail_create: true,
        ..Fake::default()
    };
    assert_eq!(run_steps(&mut f), Err("no window".into()));
    assert_eq!(
        f.log,
        ["create"],
        "nothing was changed, so nothing is undone"
    );
}

#[test]
fn a_stop_asked_for_before_the_window_was_announced_destroys_it_and_tells_nobody() {
    let mut f = Fake {
        cancelled: true,
        ..Fake::default()
    };
    run_steps(&mut f).unwrap();
    assert_eq!(
        f.log,
        ["create", "destroy"],
        "the apps never heard of this host: nothing to take back"
    );
}

#[test]
fn a_panic_in_the_loop_still_destroys_the_window_and_tells_the_apps_to_go_back_to_explorer() {
    let mut f = Fake {
        panic_in_pump: true,
        ..Fake::default()
    };
    let r = catch_unwind(AssertUnwindSafe(|| {
        let _ = run_steps(&mut f);
    }));
    assert!(r.is_err());
    assert_eq!(
        f.log,
        [
            "create",
            "ready",
            "raise",
            "broadcast",
            "pump",
            "destroy",
            "broadcast"
        ]
    );
}

#[test]
fn the_window_is_raised_only_when_another_tray_window_comes_first() {
    assert!(!needs_raise(0x10, 0x10), "ours is first");
    assert!(needs_raise(0x20, 0x10), "explorer's is above");
    assert!(
        !needs_raise(0, 0x10),
        "no tray window found at all: nothing to fix"
    );
}

#[test]
fn a_fight_over_the_z_order_is_limited_and_a_quiet_period_allows_raising_again() {
    let mut l = RaiseLimiter::default();
    for i in 0..RaiseLimiter::MAX as u64 {
        assert!(l.allow(i), "{i}");
    }
    assert!(!l.allow(100), "too many in the window");
    assert!(!l.allow(RaiseLimiter::WINDOW_MS - 1));
    // The first raise left the window at 0 + 2000.
    assert!(l.allow(RaiseLimiter::WINDOW_MS), "the oldest ones aged out");
    let mut spaced = RaiseLimiter::default();
    for k in 0..100u64 {
        assert!(
            spaced.allow(k * 500),
            "a raise every half second is never limited"
        );
    }
}

#[test]
fn after_an_explorer_restart_the_apps_are_told_again_at_most_once_in_a_while() {
    let mut g = RebroadcastGate::default();
    assert!(g.allow(0), "the first restart is answered");
    assert!(!g.allow(1), "a second one right after is not");
    assert!(!g.allow(RebroadcastGate::MIN_GAP_MS - 1));
    assert!(g.allow(RebroadcastGate::MIN_GAP_MS), "a later restart is");
    assert!(
        !g.allow(RebroadcastGate::MIN_GAP_MS + 10),
        "the gap counts from the last broadcast, not the first"
    );
    // A program that answers every TaskbarCreated with its own cannot keep us broadcasting: a flood is one broadcast.
    let mut flood = RebroadcastGate::default();
    let made = (0..1000u64).filter(|t| flood.allow(*t)).count();
    assert_eq!(made, 1);
}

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
    // A panic that unwinds through a forward does not leave the thread deeper than it was.
    let _ = catch_unwind(|| {
        let _g = DepthGuard::enter();
        panic!("inside a forward");
    });
    assert_eq!(DepthGuard::depth(), 0);
}

#[test]
fn a_process_is_alive_until_it_ends_and_a_signalled_handle_is_an_ended_one() {
    use std::os::windows::io::AsRawHandle;
    assert!(process_alive(std::process::id()));
    let mut child = std::process::Command::new("cmd")
        .args(["/c", "ping -n 30 127.0.0.1 > nul"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("cmd");
    let pid = child.id();
    let handle = HANDLE(child.as_raw_handle());
    assert!(process_alive(pid) && !process_has_ended(handle), "it runs");
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(process_has_ended(handle), "its handle is signalled");
    assert!(
        !process_alive(pid),
        "and nobody can open it any more, or it is signalled"
    );
}

/// A message-only window of its own class on its own thread that stands in for explorer's taskbar: it records the
/// messages it gets and, for the first `WM_COPYDATA`, sends one back to the host while the host waits for it (what
/// explorer does when it talks to us in the middle of a call).
mod fake_explorer {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

    pub static HOST: AtomicIsize = AtomicIsize::new(0);
    pub static COPYDATA: AtomicUsize = AtomicUsize::new(0);
    pub static CLOSES: AtomicUsize = AtomicUsize::new(0);
    pub static RE_ENTER: AtomicBool = AtomicBool::new(false);

    pub const ANSWER: isize = 42;
    pub const NESTED_ANSWER: isize = 7;

    unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            policy::WM_COPYDATA => {
                let n = COPYDATA.fetch_add(1, Ordering::SeqCst);
                if n == 0 && RE_ENTER.load(Ordering::SeqCst) {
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

/// Waits for the window of `host` (the thread makes it after `spawn` returned).
fn window_of(host: &HostHandle) -> HWND {
    let until = Instant::now() + Duration::from_secs(5);
    while host.hwnd() == 0 {
        assert!(Instant::now() < until, "the host made no window");
        std::thread::sleep(Duration::from_millis(2));
    }
    hwnd_of(host.hwnd())
}

fn isolated(tag: &str) -> Options {
    Options {
        isolated_class: Some(format!("dbb_tray_host_test_{tag}_{}", std::process::id())),
        ..Options::default()
    }
}

fn send_copydata(to: HWND, dw: usize, bytes: &[u8]) -> isize {
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
    let cds = COPYDATASTRUCT {
        dwData: dw,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut c_void,
    };
    // SAFETY: `cds` and `bytes` outlive the call; `SendMessage` returns after the window procedure has run.
    unsafe {
        SendMessageW(
            to,
            policy::WM_COPYDATA,
            Some(WPARAM(0x1234)),
            Some(LPARAM(&cds as *const _ as isize)),
        )
    }
    .0
}

/// The real window code on a message-only window of a private class: another thread sends synthetic `Shell_NotifyIcon`
/// calls, the model follows, the stop leaves nothing. Explorer is never asked and nobody is told (`isolated_class`).
#[test]
fn an_isolated_host_window_takes_calls_from_another_thread_into_the_model_and_ends_cleanly() {
    use dbb_win::tray::payload::synth::{build, Spec};
    use dbb_win::tray::payload::{NIF_MESSAGE, NIF_STATE, NIF_TIP, NIM_DELETE, NIM_SETVERSION};
    use dbb_win::tray::table::NIS_HIDDEN;
    use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, IDI_APPLICATION};

    let _one = one_host();
    let mut host = spawn(1, isolated("model")).expect("a thread");
    let ours = window_of(&host);
    // SAFETY: a plain query of a window we made.
    assert!(unsafe { IsWindow(Some(ours)) }.as_bool());
    let send = |dw: usize, bytes: &[u8]| send_copydata(ours, dw, bytes);
    // SAFETY: a stock icon handle needs no cleanup.
    let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }
        .expect("a stock icon")
        .0 as isize;
    // The call names our own window, so its process is this one (it is waited on and ends with the test).
    let base = Spec {
        hwnd: raw(ours),
        uid: 1,
        hicon: icon,
        tip: "isolated".to_owned(),
        ..Spec::default()
    };

    assert_eq!(crate::tray::visible_count(), 0);
    assert_eq!(
        send(DW_DATA_TRAY, &build(&base)),
        1,
        "an add is held (explorer is not asked, the answer is ours)"
    );
    let icons = crate::tray::snapshot();
    assert_eq!(icons.len(), 1);
    assert_eq!(
        (icons[0].uid, icons[0].tip.as_str(), icons[0].version),
        (1, "isolated", 0)
    );
    assert!(
        icons[0]
            .image
            .as_ref()
            .is_some_and(|i| i.w > 0 && i.rgba.len() as u32 == i.w * i.h * 4),
        "the picture was read while the call waited"
    );
    assert_eq!(icons[0].pid, std::process::id());

    assert_eq!(
        send(
            DW_DATA_TRAY,
            &build(&Spec {
                message: NIM_SETVERSION,
                version_or_timeout: 4,
                ..base.clone()
            })
        ),
        1
    );
    assert_eq!(crate::tray::snapshot()[0].version, 4);
    let tip = Spec {
        message: dbb_win::tray::payload::NIM_MODIFY,
        flags: NIF_TIP,
        tip: "new tip".to_owned(),
        ..base.clone()
    };
    assert_eq!(send(DW_DATA_TRAY, &build(&tip)), 1);
    assert_eq!(crate::tray::snapshot()[0].tip, "new tip");
    let hide = Spec {
        message: dbb_win::tray::payload::NIM_MODIFY,
        flags: NIF_STATE | NIF_MESSAGE,
        state: NIS_HIDDEN,
        state_mask: NIS_HIDDEN,
        ..base.clone()
    };
    assert_eq!(send(DW_DATA_TRAY, &build(&hide)), 1);
    assert_eq!(
        crate::tray::visible_count(),
        0,
        "hidden by the app: kept, not listed"
    );

    // Calls that are not understood change nothing and are answered FALSE; none of them stops the window.
    let mut bad = build(&base);
    bad.truncate(100);
    assert_eq!(send(DW_DATA_TRAY, &bad), 0, "truncated");
    assert_eq!(send(DW_DATA_TRAY, &[]), 0, "empty");
    assert_eq!(
        send(0, &[1, 2, 3, 4, 5, 6, 7, 8]),
        0,
        "an app bar message is not ours to hold"
    );
    assert_eq!(
        send(
            DW_DATA_TRAY,
            &build(&Spec {
                message: NIM_DELETE,
                uid: 99,
                ..base.clone()
            })
        ),
        0,
        "an icon we do not know"
    );

    assert_eq!(
        send(
            DW_DATA_TRAY,
            &build(&Spec {
                message: NIM_DELETE,
                ..base.clone()
            })
        ),
        1
    );
    assert_eq!(crate::tray::snapshot().len(), 0);
    assert_eq!(send(DW_DATA_TRAY, &build(&base)), 1);
    assert_eq!(crate::tray::visible_count(), 1);

    // The stop: the window is gone, the class is free again, the model is empty.
    host.close();
    assert!(host.wait(Duration::from_secs(5)), "the thread ended");
    // SAFETY: a plain query.
    assert!(!unsafe { IsWindow(Some(ours)) }.as_bool());
    assert_eq!(
        crate::tray::visible_count(),
        0,
        "the icons go with the window"
    );
    let mut again = spawn(2, isolated("model")).expect("a thread");
    window_of(&again);
    again.close();
    assert!(
        again.wait(Duration::from_secs(5)),
        "the class was unregistered: a second host could be made"
    );
}

#[test]
fn a_stop_asked_for_while_the_thread_is_starting_ends_it_and_leaves_no_orphan_window() {
    let _one = one_host();
    for round in 0..30 {
        let mut host = spawn(round, isolated("early")).expect("a thread");
        host.close();
        assert!(
            host.wait(Duration::from_secs(5)),
            "round {round}: the thread ended"
        );
        assert_ne!(host.hwnd(), 0, "the window existed once");
        // SAFETY: a plain query.
        assert!(
            !unsafe { IsWindow(Some(hwnd_of(host.hwnd()))) }.as_bool(),
            "round {round}: no window is left"
        );
    }
}

#[test]
fn forwarding_inside_a_forward_is_bounded_and_a_foreign_close_or_end_of_session_does_not_stop_the_host(
) {
    use dbb_win::tray::payload::synth::{build, Spec};
    use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, SendMessageW, IDI_APPLICATION};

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

    // 1. A call is forwarded and explorer's own answer comes back. While the host waits, "explorer" sends to the host:
    // that call is forwarded from inside the wait, blocks, and cannot nest again.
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

    // 2. A tray message the host holds is still answered by explorer, once the nesting is over.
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
    assert_eq!(
        send_copydata(ours, DW_DATA_TRAY, &build(&add)),
        fake_explorer::NESTED_ANSWER,
        "explorer's answer is the app's answer"
    );
    assert_eq!(
        crate::tray::snapshot().len(),
        1,
        "and the icon is held anyway"
    );

    // 3. A WM_CLOSE from another program goes to explorer; the host stays.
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

    // 4. A bare WM_ENDSESSION is not the session ending; one after WM_QUERYENDSESSION is, and then the thread ends. A
    // cancelled end (wParam 0) takes the question back.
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

    // 5. A message that says a process ended is believed only for a process that did: this one lives on.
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

    // 6. TaskbarCreated (explorer restarted): the host notices (and, being isolated, does nothing else).
    let tc = taskbar_created();
    // SAFETY: a plain send of a registered message.
    unsafe { SendMessageW(ours, tc, Some(WPARAM(0)), Some(LPARAM(0))) };
    assert_eq!(host.counters().restarts.load(Ordering::Relaxed), 1);
    assert!(unsafe { IsWindow(Some(ours)) }.as_bool());

    // 7. The system's session end does end it: query first, then end.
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

#[test]
fn a_session_ends_the_host_only_after_the_systems_question_and_a_cancelled_end_takes_the_question_back(
) {
    let mut asked = false;
    assert!(
        !end_session(&mut asked, true),
        "a bare WM_ENDSESSION(1) from another program"
    );
    asked = true;
    assert!(
        !end_session(&mut asked, false),
        "the session end was cancelled"
    );
    assert!(!asked, "...and so was the question");
    assert!(
        !end_session(&mut asked, true),
        "a later bare WM_ENDSESSION(1) is still nobody's end of session"
    );
    asked = true;
    assert!(end_session(&mut asked, true), "asked, then ended");
    assert!(!asked);
}

#[test]
fn a_panic_in_a_callback_is_caught_answered_and_does_not_unwind_into_the_system() {
    assert_eq!(guarded("test", 7, || 3), 3);
    // (no host runs here: `HOST_TID` is 0 or another test's, which is not touched while this runs)
    let _one = one_host();
    assert_eq!(
        guarded("test", 7, || -> i32 { panic!("inside a callback") }),
        7
    );
}

#[test]
fn a_panic_in_the_window_procedure_ends_the_host_cleanly_and_the_class_is_free_again() {
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
    let _one = one_host();
    let mut host = spawn(7, isolated("panic")).expect("a thread");
    let ours = window_of(&host);
    // SAFETY: a plain send to a window of another thread; the procedure answers 0 for the panic.
    let r = unsafe { SendMessageW(ours, WM_APP_TEST_PANIC, Some(WPARAM(0)), Some(LPARAM(0))) };
    assert_eq!(r.0, 0);
    assert!(
        host.wait(Duration::from_secs(5)),
        "the thread ended on its own: the loop got a WM_QUIT"
    );
    // SAFETY: a plain query.
    assert!(
        !unsafe { IsWindow(Some(ours)) }.as_bool(),
        "the window was destroyed on the way out"
    );
    let mut again = spawn(8, isolated("panic")).expect("a thread");
    window_of(&again);
    again.close();
    assert!(
        again.wait(Duration::from_secs(5)),
        "the class was unregistered"
    );
}

#[test]
fn the_broadcast_leaves_out_this_process_and_the_guard() {
    let skip = [10, 20];
    assert!(!broadcast_target(10, &skip) && !broadcast_target(20, &skip));
    assert!(broadcast_target(30, &skip) && broadcast_target(0, &skip));
    assert!(broadcast_target(7, &[]));
}

#[test]
fn a_host_window_is_the_class_of_the_taskbar_and_the_forward_policy_is_the_spikes() {
    assert_eq!(CLASS, "Shell_TrayWnd");
    assert!(
        policy::should_forward(policy::WM_COPYDATA) && policy::should_forward(policy::WM_COMMAND)
    );
    assert!(
        !policy::should_forward(0xC000),
        "TaskbarCreated itself never loops back to explorer"
    );
}
