//! Starting and stopping the observer's thread (`Observer::spawn`), without the DLL: a start that is too slow is given up and
//! leaves nothing running, and one that finds no tray window starts anyway. The hook itself is the live test's
//! (`live.rs`, `#[ignore]`).

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassInfoExW, GetWindowThreadProcessId, SendMessageW, HWND_MESSAGE,
    WNDCLASSEXW,
};

use super::super::thread::{Gates, Target, ThreadArgs};
use super::super::{Observer, WM_APP_FOLLOW};
use super::Scratch;
use crate::tray::host::tests::one_host;
use crate::tray::host::Shared;

/// The observer windows of **this process** (a dbb-shell that runs on the machine has its own, which is not ours to judge).
fn own_windows() -> usize {
    let class: Vec<u16> = dbb_trayhook::OBSERVER_CLASS
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut found = 0;
    let mut after: Option<HWND> = None;
    // SAFETY: a NUL-terminated class name; `after` is a handle `FindWindowExW` returned.
    while let Ok(h) = unsafe {
        FindWindowExW(
            Some(HWND_MESSAGE),
            after,
            PCWSTR(class.as_ptr()),
            PCWSTR::null(),
        )
    } {
        let mut pid = 0u32;
        // SAFETY: a plain call with a live out parameter.
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        // SAFETY: no arguments.
        if pid == unsafe { GetCurrentProcessId() } {
            found += 1;
        }
        after = Some(h);
    }
    found
}

/// Neither a window of the observer's class of this process nor the registered class is left: a thread that ended is gone
/// (the next start would fail to register the class while the last one still holds it).
fn nothing_left() -> bool {
    let class: Vec<u16> = dbb_trayhook::OBSERVER_CLASS
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut info = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        ..Default::default()
    };
    // SAFETY: a NUL-terminated class name and a live out parameter.
    let registered = unsafe {
        GetClassInfoExW(
            GetModuleHandleW(None).ok().map(Into::into),
            PCWSTR(class.as_ptr()),
            &mut info,
        )
    }
    .is_ok();
    own_windows() == 0 && !registered
}

fn until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn shared() -> Arc<Shared> {
    Arc::new(Shared {
        hwnd: AtomicIsize::new(0),
        tid: AtomicU32::new(0),
        close: AtomicBool::new(false),
        counters: Default::default(),
    })
}

fn args(tray: &Arc<AtomicU32>, shared: &Arc<Shared>, gates: Gates) -> ThreadArgs {
    let (tx, rx) = sync_channel(8);
    // The host keeps the receiving end; these tests need none.
    std::mem::forget(rx);
    ThreadArgs {
        target: Target::Thread(tray.clone()),
        // A DLL that does not exist: a hook can not be installed, which is what these tests need to see not happen.
        dll: Some(std::env::temp_dir().join("dbb-observe-no-such-dll.dll")),
        cache: Some(std::env::temp_dir().join("dbb-observe-no-such-dir")),
        tx,
        shared: shared.clone(),
        cancel: Arc::new(AtomicBool::new(false)),
        gates,
    }
}

#[test]
fn a_start_that_is_too_slow_is_given_up_and_leaves_no_thread_or_window_behind() {
    let _one = one_host();
    let shared = shared();
    let tray = Arc::new(AtomicU32::new(0));
    let (go, early) = std::sync::mpsc::channel::<()>();
    let a = args(
        &tray,
        &shared,
        Gates {
            early: Some(early),
            late: None,
        },
    );
    let cancel = a.cancel.clone();
    // The thread is held after it made its window, as a slow start is (a slow disk, a scanner on the DLL).
    let started = Observer::spawn(a, Duration::from_millis(100));
    assert!(started.is_err(), "no start in 100 ms");
    assert!(cancel.load(Ordering::SeqCst), "the starter gave it up");
    // (On a loaded machine the thread may not have made its window yet when the 100 ms are over.)
    until("the thread made its window and waits", || {
        own_windows() == 1
    });

    // It gets going again: it sees it was given up, undoes what it made and ends.
    go.send(()).expect("the thread waits for it");
    until("the given-up thread's window is gone", nothing_left);
    assert_eq!(
        shared.counters.hook_installs.load(Ordering::SeqCst),
        0,
        "no hook was installed by a thread nobody holds"
    );
}

#[test]
fn a_start_that_finishes_just_after_the_timeout_is_ended_too() {
    let _one = one_host();
    let shared = shared();
    let tray = Arc::new(AtomicU32::new(0));
    // Not gated: the thread is quick, and the "timeout" is 0 ms, so it is given up in a race with its own `ready`. Whichever
    // side wins, nothing may be left running.
    for _ in 0..20 {
        let a = args(&tray, &shared, Gates::default());
        let _ = Observer::spawn(a, Duration::ZERO);
    }
    until("every thread given up has ended", nothing_left);
}

#[test]
fn explorer_without_a_tray_window_at_the_start_does_not_stop_the_observer_which_hooks_later() {
    let _one = one_host();
    let tmp = Scratch::new("no-tray");
    let shared = shared();
    let tray = Arc::new(AtomicU32::new(0));
    let mut a = args(&tray, &shared, Gates::default());
    a.cache = Some(tmp.0.join("hook"));
    let observer = Observer::spawn(a, Duration::from_secs(5))
        .expect("the observer starts without a tray to hook");
    assert_eq!(own_windows(), 1, "its window is there for the hook to find");
    assert_eq!(shared.counters.hook_installs.load(Ordering::SeqCst), 0);

    // `TaskbarCreated` while there is still no tray: nothing to do, and the thread lives.
    let ask = |observer: &Observer| {
        // SAFETY: a plain send to the observer's window; it returns once the thread handled it.
        unsafe {
            SendMessageW(
                HWND(observer.window as *mut _),
                WM_APP_FOLLOW,
                Some(WPARAM(0)),
                Some(LPARAM(0)),
            )
        };
    };
    ask(&observer);
    assert_eq!(shared.counters.hook_installs.load(Ordering::SeqCst), 0);

    // Explorer has a tray thread now: `follow` goes for the hook. (The DLL of this test does not exist, so it is a logged
    // failure, not an install; the live test installs for real.) The thread is still up.
    tray.store(4242, Ordering::SeqCst);
    ask(&observer);
    assert_eq!(shared.counters.hook_installs.load(Ordering::SeqCst), 0);
    assert_eq!(
        own_windows(),
        1,
        "a failed install does not end the observer"
    );

    observer.stop();
    assert_eq!(own_windows(), 0, "stop ends it and removes its window");
}
