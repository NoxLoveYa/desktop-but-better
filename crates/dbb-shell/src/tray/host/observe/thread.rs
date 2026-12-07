//! The observer's thread: a message-only window that explorer's hook sends its reports to, the hook itself, and the loop.
//!
//! One thread owns all of it, so the hook is installed and removed by the thread that answers its reports, and the window
//! exists before the hook does. A report is answered while explorer's tray thread waits (the app that made the call waits too),
//! so the window procedure does what has to be done while the sender is blocked (its `HICON` is valid) and nothing that waits:
//! it never sends a message to explorer.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Sender, SyncSender};
use std::sync::Arc;

use dbb_trayhook::{OBSERVED_TRAY_CALL, OBSERVER_CLASS};
use dbb_win::tray::payload::{self, MAX_PAYLOAD};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    RegisterClassExW, TranslateMessage, UnregisterClassW, HHOOK, HWND_MESSAGE, MSG, WM_COPYDATA,
    WNDCLASSEXW,
};

use super::apply::Observed;
use super::hook::{self, HookLib};
use super::plan::{self, Follow, Tray};
use super::{own, stamps, wake, WM_APP_FOLLOW};
use crate::tray::host::explorer::find_explorer_tray;
use crate::tray::host::forward::{read_picture, wants_icon};
use crate::tray::host::{guarded, pid_of, wide, Shared, HOST_HWND};

/// What the hook is put on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The thread of explorer's `Shell_TrayWnd`, looked up (again, after a restart) by process.
    Explorer,
    /// Tests: this thread.
    Thread(u32),
}

/// What the thread is started with.
pub struct ThreadArgs {
    pub target: Target,
    /// Where the DLL ships (`None`: next to the running program) and where its copies live (`None`: the settings folder).
    pub dll: Option<PathBuf>,
    pub cache: Option<PathBuf>,
    pub tx: SyncSender<Observed>,
    pub shared: Arc<Shared>,
}

/// The state of the thread, reached by its window procedure.
struct ThreadState {
    tx: SyncSender<Observed>,
    shared: Arc<Shared>,
    target: Target,
    hook: Option<HHOOK>,
    hooked: Tray,
    lib: HookLib,
}

impl Drop for ThreadState {
    /// The hook goes before the library (field drop order: this runs first).
    fn drop(&mut self) {
        if let Some(h) = self.hook.take() {
            hook::remove(h);
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<ThreadState>> = const { RefCell::new(None) };
}

/// The tray window and thread the hook should be on now (`(0, 0)`: none).
fn current_tray(target: Target) -> Tray {
    match target {
        Target::Thread(tid) => (0, tid),
        Target::Explorer => {
            let ours = HOST_HWND.load(Ordering::Acquire);
            find_explorer_tray(ours).map_or((0, 0), |(h, _)| (h, hook::thread_of(h)))
        }
    }
}

impl ThreadState {
    /// Puts the hook on `now`'s thread (the old one is removed first: it died with explorer's old thread, or it is the same).
    fn install(&mut self, now: Tray) -> Result<(), String> {
        if let Some(old) = self.hook.take() {
            // Fails when the thread is gone: nothing to undo then.
            if !hook::remove(old) {
                log::debug!("tray observer: the old hook was gone already");
            }
        }
        self.hooked = (0, 0);
        let hook = self.lib.install(now.1)?;
        self.hook = Some(hook);
        self.hooked = now;
        self.shared
            .counters
            .hook_installs
            .fetch_add(1, Ordering::Relaxed);
        log::info!(
            "tray observer: hook installed on thread {} of {} (window {:#x})",
            now.1,
            crate::tray::host::forward::calls::who(pid_of(now.0)),
            now.0
        );
        Ok(())
    }

    /// Explorer may have restarted: hook its new tray thread when it is not the one hooked.
    fn follow(&mut self) {
        let now = current_tray(self.target);
        if let Follow::Install { tid } = plan::follow(self.hooked, now) {
            if let Err(e) = self.install(now) {
                log::warn!("tray observer: no hook on explorer's new tray thread {tid}: {e}");
            }
        }
    }
}

/// Everything the thread made, undone however the thread ends.
struct Window {
    hwnd: HWND,
    class: Vec<u16>,
}

impl Drop for Window {
    fn drop(&mut self) {
        // The hook goes first: no report can arrive for a window that is going.
        STATE.with(|s| drop(s.borrow_mut().take()));
        // SAFETY: made by this thread; destroying a window that is gone fails harmlessly.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            if let Ok(inst) = GetModuleHandleW(None) {
                let _ = UnregisterClassW(PCWSTR(self.class.as_ptr()), Some(inst.into()));
            }
        }
    }
}

fn make_window() -> Result<Window, String> {
    let class = wide(OBSERVER_CLASS);
    // SAFETY: no arguments.
    let inst = unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandle: {e}"))?;
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(observer_proc),
        hInstance: inst.into(),
        lpszClassName: PCWSTR(class.as_ptr()),
        ..Default::default()
    };
    // SAFETY: `wc` and the class name outlive the call.
    if unsafe { RegisterClassExW(&wc) } == 0 {
        return Err(format!(
            "RegisterClassEx({OBSERVER_CLASS}): {}",
            windows::core::Error::from_thread()
        ));
    }
    // SAFETY: the class is registered; every pointer outlives the call. A message-only window: never enumerated, never shown.
    let made = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(class.as_ptr()),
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
    };
    match made {
        Ok(hwnd) => Ok(Window { hwnd, class }),
        Err(e) => {
            // SAFETY: registered above by this function.
            let _ = unsafe { UnregisterClassW(PCWSTR(class.as_ptr()), Some(inst.into())) };
            Err(format!("CreateWindowEx({OBSERVER_CLASS}): {e}"))
        }
    }
}

/// What the thread tells its starter: the window and the thread, or why it cannot observe.
pub type Ready = Result<(isize, u32), String>;

/// The thread's body: the window, the DLL's copy, the hook, then the loop until `WM_QUIT`.
pub fn run(args: ThreadArgs, ready: Sender<Ready>) {
    let up = (|| -> Result<Window, String> {
        let window = make_window()?;
        let src = args
            .dll
            .clone()
            .or_else(super::cache::shipped_dll)
            .ok_or("no path for the hook DLL")?;
        let dir = args
            .cache
            .clone()
            .or_else(super::cache::default_dir)
            .ok_or("no folder for the hook DLL's copy")?;
        let copy = super::cache::ensure(&src, &dir)?;
        let lib = HookLib::load(&copy)?;
        // Stored before the hook exists: a report that comes at once finds the state.
        STATE.with(|s| {
            *s.borrow_mut() = Some(ThreadState {
                tx: args.tx.clone(),
                shared: args.shared.clone(),
                target: args.target,
                hook: None,
                hooked: (0, 0),
                lib,
            });
        });
        let now = current_tray(args.target);
        if now.1 == 0 {
            return Err("explorer has no tray window to hook".to_owned());
        }
        STATE
            .with(|s| s.borrow_mut().as_mut().map(|st| st.install(now)))
            .unwrap_or_else(|| Err("no state".to_owned()))?;
        Ok(window)
    })();
    let window = match up {
        Ok(w) => w,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    // SAFETY: no arguments.
    let tid = unsafe { GetCurrentThreadId() };
    let _ = ready.send(Ok((window.hwnd.0 as isize, tid)));
    let mut msg = MSG::default();
    // SAFETY: the standard message loop of the window's thread; it ends on the `WM_QUIT` the handle posts.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    drop(window);
}

unsafe extern "system" fn observer_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // A panic must not unwind out of a window procedure: the message gets 0 and the host ends (`guarded`).
    guarded(
        "the observer's window procedure",
        LRESULT(0),
        || match msg {
            WM_COPYDATA => on_report(lp),
            WM_APP_FOLLOW => {
                STATE.with(|s| {
                    if let Ok(mut g) = s.try_borrow_mut() {
                        if let Some(st) = g.as_mut() {
                            st.follow();
                        }
                    }
                });
                LRESULT(0)
            }
            // SAFETY: default handling of a message of our own window.
            _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
        },
    )
}

/// One report of the hook: the bytes of a call explorer received. Its sender is blocked until this returns: copy the bytes,
/// stamp the call, drop it when it is one of our own forwards, parse it, read the picture it carries, hand it to the host.
fn on_report(lp: LPARAM) -> LRESULT {
    let cds = lp.0 as *const COPYDATASTRUCT;
    // SAFETY: for `WM_COPYDATA` the system passes a valid `COPYDATASTRUCT` whose `lpData` addresses `cbData` readable bytes
    // for the duration of this call. The magic and the size are checked before the slice is made.
    let bytes = unsafe {
        let Some(c) = cds.as_ref() else {
            return LRESULT(0);
        };
        let size = c.cbData as usize;
        if c.dwData != OBSERVED_TRAY_CALL || size == 0 || size > MAX_PAYLOAD || c.lpData.is_null() {
            return LRESULT(0);
        }
        std::slice::from_raw_parts(c.lpData as *const u8, size).to_vec()
    };
    let stamp = stamps::next_stamp();
    let Some((tx, shared)) = STATE.with(|s| {
        s.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|st| (st.tx.clone(), st.shared.clone())))
    }) else {
        return LRESULT(0);
    };
    let counters = &shared.counters;
    if own::reported_is_ours(&bytes) {
        counters.own_dropped.fetch_add(1, Ordering::Relaxed);
        return LRESULT(1);
    }
    let sent = match payload::parse(&bytes) {
        Ok(p) => {
            let image = wants_icon(&p).then(|| read_picture(&p)).flatten();
            tx.try_send(Observed::Call {
                stamp,
                packet: Box::new(p),
                image,
            })
        }
        Err(e) => tx.try_send(Observed::Bad {
            why: e.to_string(),
            size: bytes.len(),
        }),
    };
    match sent {
        Ok(()) => wake(),
        Err(_) => {
            counters.observed_lost.fetch_add(1, Ordering::Relaxed);
        }
    }
    LRESULT(1)
}
