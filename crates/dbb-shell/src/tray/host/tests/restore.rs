//! The saved icons put back when the start's re-add window is over (`host::restore`), on a real host window of a private class
//! with the fake explorer of the forward tests. The window of "the app" is in this process, so its process and executable are
//! the test's own.

use super::forward::fake_explorer::{self, Fake};
use super::*;
use std::sync::atomic::AtomicUsize;

use dbb_win::tray::payload::synth::{build, Spec};
use dbb_win::tray::payload::{NIM_ADD, NIM_DELETE};
use dbb_win::tray::saved::{Picture, SavedIcon, SavedSet};
use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, SendMessageW, IDI_APPLICATION};

use crate::tray::host::explorer::taskbar_created;
use crate::tray::host::forward::FORWARD_LOG;
use crate::tray::host::messages::WM_APP_TEST_RESTORE;

/// A handle that is no window.
const DEAD: isize = 0x7FFF_FFF0;

/// A window of this process that counts the `TaskbarCreated` it is posted.
pub(super) mod app {
    use super::*;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        PostMessageW, PostThreadMessageW, RegisterClassExW, UnregisterClassW, HWND_MESSAGE, MSG,
        WM_APP, WM_QUIT, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_POPUP,
    };

    pub static TOLD: AtomicUsize = AtomicUsize::new(0);
    static BARRIER: AtomicUsize = AtomicUsize::new(0);
    const WM_BARRIER: u32 = WM_APP + 1;

    unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == taskbar_created() {
            TOLD.fetch_add(1, Ordering::SeqCst);
            LRESULT(0)
        } else if msg == WM_BARRIER {
            BARRIER.fetch_add(1, Ordering::SeqCst);
            LRESULT(0)
        } else {
            // SAFETY: default handling of a message of this window.
            unsafe { DefWindowProcW(h, msg, wp, lp) }
        }
    }

    pub struct App {
        pub hwnd: isize,
        tid: u32,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    pub fn start(class: &str) -> App {
        TOLD.store(0, Ordering::SeqCst);
        BARRIER.store(0, Ordering::SeqCst);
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
            .expect("the app's window");
        App {
            hwnd,
            tid,
            thread: Some(thread),
        }
    }

    impl App {
        /// Waits until the window has handled everything posted to it before this call (posted messages come in order).
        pub fn settled(&self) {
            let before = BARRIER.load(Ordering::SeqCst);
            // SAFETY: a plain post to a window of another thread.
            unsafe { PostMessageW(Some(hwnd_of(self.hwnd)), WM_BARRIER, WPARAM(0), LPARAM(0)) }
                .expect("a post to the app");
            let until = Instant::now() + Duration::from_secs(5);
            while BARRIER.load(Ordering::SeqCst) == before {
                assert!(Instant::now() < until, "the app did not answer");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }

    impl Drop for App {
        fn drop(&mut self) {
            // SAFETY: a plain post to the thread of the window.
            let _ = unsafe { PostThreadMessageW(self.tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
}

fn this_exe() -> String {
    crate::tray::exe_of_pid(std::process::id()).expect("the test's own executable")
}

/// An icon of the app's window as the last run saved it.
fn saved(hwnd: isize, uid: u32) -> SavedIcon {
    SavedIcon {
        hwnd,
        uid,
        pid: std::process::id(),
        exe: this_exe(),
        guid: None,
        callback_msg: 0x401,
        version: 4,
        state: 0,
        show_tip: false,
        tip: format!("saved {uid}"),
        picture: Picture::fit(1, 1, &[9, 9, 9, 255]),
    }
}

/// A host that holds `icons` to put back, the fake explorer it asks and the app's window.
pub(super) struct Rig {
    pub(super) host: HostHandle,
    pub(super) ours: HWND,
    pub(super) app: app::App,
    _fake: Fake,
}

pub(super) fn rig(
    tag: &str,
    forward_to: Option<isize>,
    icons: impl FnOnce(isize) -> Vec<SavedIcon>,
) -> Rig {
    fake_explorer::FALSE_ANSWER.store(false, Ordering::SeqCst);
    fake_explorer::RE_ENTER.store(false, Ordering::SeqCst);
    fake_explorer::DELAY_MS.store(0, Ordering::SeqCst);
    crate::tray::host::restore::TEST_BUDGET_MS.store(3000, Ordering::SeqCst);
    let fake = fake_explorer::start(&format!(
        "dbb_fake_explorer_restore_{tag}_{}",
        std::process::id()
    ));
    let app = app::start(&format!("dbb_restore_app_{tag}_{}", std::process::id()));
    let host = spawn(
        7,
        Options {
            forward_to: forward_to.or(Some(fake.hwnd)),
            restore: Some(SavedSet {
                icons: icons(app.hwnd),
            }),
            ..isolated(tag)
        },
    )
    .expect("a thread");
    let ours = window_of(&host);
    Rig {
        host,
        ours,
        app,
        _fake: fake,
    }
}

impl Rig {
    /// The end of the re-add window, which an isolated host has no broadcast to reach.
    fn end_of_the_window(&self) {
        // SAFETY: a plain send to a window of another thread; it returns once the pass is over.
        unsafe { SendMessageW(self.ours, WM_APP_TEST_RESTORE, None, None) };
    }

    /// A call of the app's, as `Shell_NotifyIcon` sends it; the host's answer.
    pub(super) fn call(&self, message: u32, uid: u32, tip: &str) -> isize {
        // SAFETY: a stock icon handle needs no cleanup.
        let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }
            .expect("a stock icon")
            .0 as isize;
        let spec = Spec {
            message,
            hwnd: self.app.hwnd,
            uid,
            hicon: icon,
            tip: tip.to_owned(),
            ..Spec::default()
        };
        send_copydata(self.ours, DW_DATA_TRAY, &build(&spec))
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.host.close();
        assert!(self.host.wait(Duration::from_secs(5)), "the thread ended");
    }
}

pub(super) fn held_uids() -> Vec<u32> {
    let mut v: Vec<u32> = crate::tray::snapshot().iter().map(|i| i.uid).collect();
    v.sort_unstable();
    v
}

/// The icons the saved file would have now: the ones held, then the entries of the last run not decided yet.
fn saved_uids() -> Vec<u32> {
    crate::tray::model()
        .saved_set()
        .icons
        .iter()
        .map(|i| i.uid)
        .collect()
}

#[test]
fn an_icon_is_put_back_only_when_every_check_holds() {
    let _one = one_host();
    let rig = rig("checks", None, |h| {
        let mut other_pid = saved(h, 3);
        other_pid.pid += 1;
        let mut other_exe = saved(h, 4);
        other_exe.exe = "c:\\somewhere\\other.exe".into();
        vec![
            saved(h, 1),
            saved(DEAD, 2),
            other_pid,
            other_exe,
            saved(h, 5),
            saved(h, 6),
        ]
    });
    // The app deleted icon 5 lately, and added icon 6 again by itself.
    rig.call(NIM_DELETE, 5, "");
    assert_eq!(rig.call(NIM_ADD, 6, "added"), 1);
    assert_eq!(held_uids(), [6]);
    let asked = fake_explorer::COPYDATA.load(Ordering::SeqCst);
    assert_eq!(
        saved_uids(),
        [6, 1, 2, 3, 4, 5],
        "before the pass the held icon, then the entries not decided yet"
    );

    rig.end_of_the_window();

    assert_eq!(
        held_uids(),
        [1, 6],
        "only icon 1 came back: 2 has no window, 3 and 4 are another program's, 5 was deleted, 6 is held"
    );
    assert_eq!(
        saved_uids(),
        [6, 1],
        "every other entry was decided for good (definite reasons), so it left the file"
    );
    assert_eq!(
        fake_explorer::COPYDATA.load(Ordering::SeqCst) - asked,
        0,
        "explorer is not asked: its reply to a call without data does not tell a held icon from an unknown one"
    );
    let back = crate::tray::snapshot()
        .into_iter()
        .find(|i| i.uid == 1)
        .expect("icon 1");
    assert_eq!(
        (back.version, back.callback_msg, back.tip.as_str(), back.pid),
        (4, 0x401, "saved 1", std::process::id()),
        "its saved version and callback, so a click is delivered as before"
    );
    assert_eq!(
        back.image.as_ref().map(|i| i.rgba.clone()),
        Some(vec![9, 9, 9, 255])
    );
    let kept = crate::tray::snapshot()
        .into_iter()
        .find(|i| i.uid == 6)
        .expect("icon 6");
    assert_eq!(kept.tip, "added", "a held icon is left as the app made it");
}

#[test]
fn a_held_icon_is_restored_whatever_explorer_would_answer_and_explorer_is_not_asked() {
    let _one = one_host();
    {
        // Explorer's reply to a call without data is FALSE for a held icon too (measured 2026-12-06): it decides nothing.
        let rig = rig("false", None, |h| vec![saved(h, 1), saved(h, 2)]);
        fake_explorer::FALSE_ANSWER.store(true, Ordering::SeqCst);
        let asked = fake_explorer::COPYDATA.load(Ordering::SeqCst);
        assert_eq!(saved_uids(), [1, 2]);
        rig.end_of_the_window();
        assert_eq!(held_uids(), [1, 2]);
        assert_eq!(
            fake_explorer::COPYDATA.load(Ordering::SeqCst) - asked,
            0,
            "nothing was sent to explorer"
        );
        assert_eq!(
            saved_uids(),
            [1, 2],
            "both are held now, so both are listed"
        );
        rig.app.settled();
        assert_eq!(app::TOLD.load(Ordering::SeqCst), 1, "the app is told once");
        fake_explorer::FALSE_ANSWER.store(false, Ordering::SeqCst);
    }
    {
        // A window that does not answer is no reason to wait or to keep the icons out.
        let rig = rig("silent", Some(DEAD), |h| vec![saved(h, 1), saved(h, 2)]);
        FORWARD_LOG
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        rig.end_of_the_window();
        assert_eq!(held_uids(), [1, 2]);
        assert!(
            FORWARD_LOG
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .is_empty(),
            "no wait for explorer at all"
        );
    }
}

#[test]
fn the_check_that_failed_is_named() {
    use crate::tray::host::restore::{same_program, Gone, Skipped};
    let _one = one_host();
    let app = app::start(&format!("dbb_restore_app_named_{}", std::process::id()));
    assert_eq!(same_program(&saved(app.hwnd, 1)), Ok(()));
    assert_eq!(same_program(&saved(DEAD, 1)), Err(Gone::Window));
    let mut pid = saved(app.hwnd, 1);
    pid.pid += 1;
    assert_eq!(same_program(&pid), Err(Gone::Pid));
    let mut exe = saved(app.hwnd, 1);
    exe.exe = "c:\\somewhere\\other.exe".into();
    assert_eq!(same_program(&exe), Err(Gone::Exe));
    let names: Vec<&str> = [
        Skipped::Held,
        Skipped::Deleted,
        Skipped::Gone(Gone::Window),
        Skipped::Gone(Gone::Pid),
        Skipped::Gone(Gone::Exe),
        Skipped::Undecided,
    ]
    .iter()
    .map(|s| s.name())
    .collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), names.len(), "each reason reads differently");
}

#[test]
fn a_restored_icon_gets_taskbar_created_once_and_a_later_add_merges_into_it() {
    let _one = one_host();
    let rig = rig("told", None, |h| vec![saved(h, 1), saved(h, 2)]);
    rig.end_of_the_window();
    assert_eq!(held_uids(), [1, 2]);
    rig.app.settled();
    assert_eq!(
        app::TOLD.load(Ordering::SeqCst),
        1,
        "two icons of one process: one TaskbarCreated"
    );

    // The app answers it: adds its icon again. The held icon is updated, nothing is added, and it stays at version 4.
    assert_eq!(rig.call(NIM_ADD, 1, "again"), 1);
    let icons = crate::tray::snapshot();
    assert_eq!(icons.len(), 2, "no duplicate in the row");
    let one = icons.iter().find(|i| i.uid == 1).expect("icon 1");
    assert_eq!((one.tip.as_str(), one.version), ("again", 4));
    assert_eq!(app::TOLD.load(Ordering::SeqCst), 1);
}

#[test]
fn the_pass_runs_once_per_start_and_not_after_an_explorer_restart() {
    let _one = one_host();
    {
        let rig = rig("once", None, |h| vec![saved(h, 1)]);
        rig.end_of_the_window();
        assert_eq!(held_uids(), [1]);
        // The icon goes (its process ended, say), and the end of another window does not bring it back.
        assert!(crate::tray::remove_pid(std::process::id()));
        assert_eq!(held_uids(), Vec::<u32>::new());
        rig.end_of_the_window();
        assert_eq!(held_uids(), Vec::<u32>::new(), "the list was used up");
    }
    {
        let rig = rig("restart", None, |h| vec![saved(h, 1)]);
        // SAFETY: a plain send of a registered message.
        unsafe {
            SendMessageW(
                rig.ours,
                taskbar_created(),
                Some(WPARAM(0)),
                Some(LPARAM(0)),
            )
        };
        assert_eq!(rig.host.counters().restarts.load(Ordering::Relaxed), 1);
        rig.end_of_the_window();
        assert_eq!(
            held_uids(),
            Vec::<u32>::new(),
            "after an explorer restart every app adds its icon by itself"
        );
    }
}

#[test]
fn a_host_with_nothing_to_ask_puts_nothing_back() {
    let _one = one_host();
    // An isolated host that forwards to no window never restores, whatever it was given.
    {
        let fake = fake_explorer::start(&format!(
            "dbb_fake_explorer_restore_none_{}",
            std::process::id()
        ));
        let app = app::start(&format!("dbb_restore_app_none_{}", std::process::id()));
        let mut host = spawn(
            8,
            Options {
                restore: Some(SavedSet {
                    icons: vec![saved(app.hwnd, 1)],
                }),
                ..isolated("none")
            },
        )
        .expect("a thread");
        let ours = window_of(&host);
        // SAFETY: a plain send to a window of another thread.
        unsafe { SendMessageW(ours, WM_APP_TEST_RESTORE, None, None) };
        assert_eq!(held_uids(), Vec::<u32>::new());
        host.close();
        assert!(host.wait(Duration::from_secs(5)));
        drop((app, fake));
    }
    // And one that was given nothing does nothing at the end of the window.
    let mut host = spawn(9, isolated("empty")).expect("a thread");
    let ours = window_of(&host);
    // SAFETY: as above.
    unsafe { SendMessageW(ours, WM_APP_TEST_RESTORE, None, None) };
    assert_eq!(held_uids(), Vec::<u32>::new());
    host.close();
    assert!(host.wait(Duration::from_secs(5)));
}

mod pass;
