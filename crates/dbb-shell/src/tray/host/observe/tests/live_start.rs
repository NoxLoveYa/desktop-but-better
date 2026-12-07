//! Two more in-process live checks of the observer's thread with the built DLL (`#[ignore]`, same setup as `live.rs`: run
//! `cargo build -p dbb-trayhook`, then `cargo test -p dbb-shell observe::tests::live_start -- --ignored`, no dbb-shell
//! running): an observer that starts before explorer has a tray window and hooks it later, and a start that is given up after
//! its hook was installed removes the hook.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::Arc;
use std::time::Duration;

use dbb_win::tray::payload::synth::{build, Spec};
use dbb_win::tray::payload::NIM_ADD;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, SendMessageW, WM_COPYDATA};

use super::live::{built_dll, observer_window, until, FakeTray};
use super::Scratch;
use crate::tray::host::observe::thread::{Gates, Target, ThreadArgs};
use crate::tray::host::observe::{Observed, Observer, WM_APP_FOLLOW};
use crate::tray::host::tests::one_host;
use crate::tray::host::Shared;

fn shared() -> Arc<Shared> {
    Arc::new(Shared {
        hwnd: AtomicIsize::new(0),
        tid: AtomicU32::new(0),
        close: AtomicBool::new(false),
        counters: Default::default(),
    })
}

fn call() -> Vec<u8> {
    build(&Spec {
        message: NIM_ADD,
        hwnd: 0x1234,
        uid: 1,
        hicon: 0,
        ..Spec::default()
    })
}

fn args(
    tray: &Arc<AtomicU32>,
    shared: &Arc<Shared>,
    cache: &Scratch,
    gates: Gates,
) -> (ThreadArgs, std::sync::mpsc::Receiver<Observed>) {
    let (tx, rx) = sync_channel(8);
    let args = ThreadArgs {
        target: Target::Thread(tray.clone()),
        dll: Some(built_dll()),
        cache: Some(cache.0.join("hook")),
        tx,
        shared: shared.clone(),
        cancel: Arc::new(AtomicBool::new(false)),
        gates,
    };
    (args, rx)
}

fn follow(observer_window: HWND) {
    // SAFETY: a plain send to the observer's window; it returns once the thread handled it.
    unsafe {
        SendMessageW(
            observer_window,
            WM_APP_FOLLOW,
            Some(WPARAM(0)),
            Some(LPARAM(0)),
        )
    };
}

#[test]
#[ignore = "needs the built dbb_trayhook.dll and no running dbb-shell; see the module's header"]
fn an_observer_started_without_a_tray_window_hooks_it_when_it_appears() {
    assert!(observer_window().is_none(), "stop dbb-shell first");
    let _one = one_host();
    let tmp = Scratch::new("live-no-tray");
    let (shared, tray_tid) = (shared(), Arc::new(AtomicU32::new(0)));
    let (args, rx) = args(&tray_tid, &shared, &tmp, Gates::default());
    let observer = Observer::spawn(args, Duration::from_secs(5)).expect("started with no tray");
    let window = observer_window().expect("the observer's window");
    assert_eq!(shared.counters.hook_installs.load(Ordering::SeqCst), 0);

    // Explorer's tray window appears (a `TaskbarCreated` follows): the observer hooks it.
    let tray = FakeTray::start();
    tray_tid.store(tray.tid, Ordering::SeqCst);
    follow(window);
    assert_eq!(shared.counters.hook_installs.load(Ordering::SeqCst), 1);
    tray.send(&call());
    match rx.recv_timeout(Duration::from_secs(5)).expect("a report") {
        Observed::Call {
            packet,
            explorer_held,
            ..
        } => assert_eq!((packet.nid.uid, explorer_held), (1, true)),
        Observed::Bad { why, .. } => panic!("not parsed: {why}"),
    }
    observer.stop();
    assert!(observer_window().is_none());
}

#[test]
#[ignore = "needs the built dbb_trayhook.dll and no running dbb-shell; see the module's header"]
fn a_start_given_up_after_its_hook_was_installed_removes_the_hook_and_ends() {
    assert!(observer_window().is_none(), "stop dbb-shell first");
    let _one = one_host();
    let tmp = Scratch::new("live-late");
    let tray = FakeTray::start();
    let (shared, tray_tid) = (shared(), Arc::new(AtomicU32::new(tray.tid)));
    let (go, late) = std::sync::mpsc::channel::<()>();
    let (args, rx) = args(
        &tray_tid,
        &shared,
        &tmp,
        Gates {
            early: None,
            late: Some(late),
        },
    );
    // The thread installs its hook, then waits before it says it is ready (a slow DLL scan, say).
    let started = Observer::spawn(args, Duration::from_millis(300));
    assert!(started.is_err(), "not ready in 300 ms");
    until("the hook was installed", || {
        shared.counters.hook_installs.load(Ordering::SeqCst) == 1
    });

    go.send(()).expect("the thread waits");
    until("the given-up thread is gone", || {
        observer_window().is_none()
    });

    // The hook must be gone, not merely without a window to report to: a window of the observer's class (of this process,
    // so a trusted one) takes the place of the thread's, and a hook that is still on the tray thread would report to it.
    assert_eq!(
        dbb_trayhook::OBSERVER_CLASS,
        "DesktopButBetter.TrayObserver"
    );
    let _sink = FakeTray::start_with(w!("DesktopButBetter.TrayObserver"), sink_proc);
    tray.send(&call());
    assert_eq!(
        SINK_SEEN.load(Ordering::SeqCst),
        0,
        "no orphan hook after the start was given up"
    );
    assert!(rx.try_recv().is_err());
}

/// Reports that reached the stand-in observer window.
static SINK_SEEN: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn sink_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA {
        SINK_SEEN.fetch_add(1, Ordering::SeqCst);
        return LRESULT(1);
    }
    // SAFETY: default handling of a message of our own window.
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}
