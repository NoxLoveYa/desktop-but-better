//! The observer's thread: a message-only window that explorer's hook sends its reports to, the hook itself, and the loop.
//!
//! One thread owns all of it, so the hook is installed and removed by the thread that answers its reports, and the window
//! exists before the hook does. A report is answered while explorer's tray thread waits (the app that made the call waits too),
//! so the window procedure does what has to be done while the sender is blocked (its `HICON` is valid) and nothing that waits:
//! it never sends a message to explorer.
//!
//! The thread starts even when explorer has no tray window yet: it hooks the tray thread when `follow` finds one.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Sender, SyncSender};
use std::sync::Arc;

use dbb_trayhook::{filter, OBSERVED_TRAY_CALL, OBSERVER_CLASS};
use dbb_win::tray::payload::{self, MAX_PAYLOAD};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    RegisterClassExW, TranslateMessage, UnregisterClassW, HHOOK, HWND_MESSAGE, MSG, WM_COPYDATA,
    WNDCLASSEXW,
};

use super::apply::Observed;
use super::cache::Verified;
use super::hook::{self, HookLib};
use super::plan::{self, Follow, Tray};
use super::{own, stamps, wake, WM_APP_FOLLOW, WM_APP_STOP};
use crate::tray::host::explorer::find_explorer_tray;
use crate::tray::host::forward::{read_picture, wants_icon};
use crate::tray::host::{guarded, pid_of, wide, Shared, HOST_HWND};

/// What the hook is put on.
#[derive(Clone, Debug)]
pub enum Target {
    /// The thread of explorer's `Shell_TrayWnd`, looked up (again, after a restart) by process.
    Explorer,
    /// Tests: the thread whose id is in the cell (0: none yet).
    Thread(Arc<AtomicU32>),
}

/// Tests: points where the thread waits for the test, to make a start as slow as the test wants.
#[cfg(test)]
#[derive(Default)]
pub struct Gates {
    /// After the window exists, before the thread looks at `cancel` (a slow start before any hook).
    pub early: Option<std::sync::mpsc::Receiver<()>>,
    /// After the hook is installed, before the thread says it is ready (a slow start that got as far as the hook).
    pub late: Option<std::sync::mpsc::Receiver<()>>,
}

/// What the thread is started with.
pub struct ThreadArgs {
    pub target: Target,
    /// Where the DLL ships (`None`: next to the running program) and where its copies live (`None`: the settings folder).
    pub dll: Option<PathBuf>,
    pub cache: Option<PathBuf>,
    pub tx: SyncSender<Observed>,
    pub shared: Arc<Shared>,
    /// Set by the starter when it stops waiting for the thread: a thread that is not up yet ends without a hook, one that is
    /// removes its hook and ends. Nothing is left running that nobody holds.
    pub cancel: Arc<AtomicBool>,
    #[cfg(test)]
    pub gates: Gates,
}

/// The state of the thread, reached by its window procedure.
struct ThreadState {
    tx: SyncSender<Observed>,
    shared: Arc<Shared>,
    target: Target,
    dll: Option<PathBuf>,
    cache: Option<PathBuf>,
    hook: Option<HHOOK>,
    hooked: Tray,
    /// Loaded when the first hook is installed (not at the start of a thread that has no tray window to hook yet).
    lib: Option<HookLib>,
    /// The verified copy of the DLL, held open (shared for reading only) as long as the observer lives, after `lib`: explorer
    /// maps the DLL by path when it first calls the hook and again after it restarts, and what it maps must be the file that
    /// was hashed. Dropped after `lib` (field order).
    verified: Option<Verified>,
    /// The thread was told to stop: the hook is gone and a `follow` still in the queue installs none.
    stopping: bool,
}

impl Drop for ThreadState {
    /// The hook goes before the library (this runs before the fields drop) and the library before the file's hold.
    fn drop(&mut self) {
        self.remove_hook();
        flush_lost(&self.shared);
    }
}

thread_local! {
    static STATE: RefCell<Option<ThreadState>> = const { RefCell::new(None) };
    /// Reports that arrived while `STATE` was borrowed (a message sent to the window inside `follow`): counted here, added to
    /// the host's counter by the next report that finds the state free.
    static LOST_BUSY: Cell<u32> = const { Cell::new(0) };
}

/// Adds the reports lost to a borrowed state to the counter of lost reports.
fn flush_lost(shared: &Shared) {
    let n = LOST_BUSY.with(Cell::take);
    if n != 0 {
        shared
            .counters
            .observed_lost
            .fetch_add(n, Ordering::Relaxed);
    }
}

/// The tray window and thread the hook should be on now (`(0, 0)`: none).
fn current_tray(target: &Target) -> Tray {
    match target {
        Target::Thread(tid) => (0, tid.load(Ordering::SeqCst)),
        Target::Explorer => {
            let ours = HOST_HWND.load(Ordering::Acquire);
            find_explorer_tray(ours).map_or((0, 0), |(h, _)| (h, hook::thread_of(h)))
        }
    }
}

impl ThreadState {
    /// Loads the DLL's copy once (a copy of the DLL named by its content, held open while it is loaded).
    fn load_lib(&mut self) -> Result<(), String> {
        if self.lib.is_some() {
            return Ok(());
        }
        let src = self
            .dll
            .clone()
            .or_else(super::cache::shipped_dll)
            .ok_or("no path for the hook DLL")?;
        let dir = self
            .cache
            .clone()
            .or_else(super::cache::default_dir)
            .ok_or("no folder for the hook DLL's copy")?;
        let copy = super::cache::ensure(&src, &dir)?;
        // `copy` holds the file open, shared for reading only: nothing can change it while it is loaded here, and `verified`
        // keeps it that way for explorer's own loads (the first hooked message, a follow after explorer restarted).
        self.lib = Some(HookLib::load(&copy.path)?);
        self.verified = Some(copy);
        Ok(())
    }

    /// Takes the hook off explorer's thread (the library stays until the state drops).
    fn remove_hook(&mut self) {
        if let Some(h) = self.hook.take() {
            hook::remove(h);
        }
        self.hooked = (0, 0);
    }

    /// The thread is about to leave its message loop: the hook goes now, while the window still answers, so explorer's tray
    /// thread never sends a report to a window that no longer reads its queue (it would wait the full timeout for each).
    fn stop(&mut self) {
        self.stopping = true;
        self.remove_hook();
    }

    /// Puts the hook on `now`'s thread (the old one is removed first: it died with explorer's old thread, or it is the same).
    fn install(&mut self, now: Tray) -> Result<(), String> {
        if let Some(old) = self.hook.take() {
            // Fails when the thread is gone: nothing to undo then.
            if !hook::remove(old) {
                log::debug!("tray observer: the old hook was gone already");
            }
        }
        self.hooked = (0, 0);
        self.load_lib()?;
        let lib = self.lib.as_ref().ok_or("the hook DLL is not loaded")?;
        let hook = lib.install(now.1)?;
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

    /// Explorer may have restarted (or has its tray window now, for a start that found none): hook its tray thread when it
    /// is not the one hooked.
    fn follow(&mut self) {
        if self.stopping {
            return;
        }
        let now = current_tray(&self.target);
        if let Follow::Install { tid } = plan::follow(self.hooked, now) {
            if let Err(e) = self.install(now) {
                log::warn!("tray observer: no hook on explorer's tray thread {tid}: {e}");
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

/// Waits for a test's go (a gate; no-op when there is none).
#[cfg(test)]
fn pass(gate: &Option<std::sync::mpsc::Receiver<()>>) {
    if let Some(g) = gate {
        let _ = g.recv();
    }
}

/// The window, the state and, when explorer has a tray thread, the hook. A thread that cannot do all of it undoes what it
/// made (the window goes when this returns an error).
fn start_up(args: &ThreadArgs) -> Result<Window, String> {
    let window = make_window()?;
    #[cfg(test)]
    pass(&args.gates.early);
    if args.cancel.load(Ordering::SeqCst) {
        return Err("the start was given up".to_owned());
    }
    // Stored before the hook exists: a report that comes at once finds the state.
    STATE.with(|s| {
        *s.borrow_mut() = Some(ThreadState {
            tx: args.tx.clone(),
            shared: args.shared.clone(),
            target: args.target.clone(),
            dll: args.dll.clone(),
            cache: args.cache.clone(),
            hook: None,
            hooked: (0, 0),
            lib: None,
            verified: None,
            stopping: false,
        });
    });
    let now = current_tray(&args.target);
    if now.1 == 0 {
        log::info!("tray observer: explorer has no tray window yet; the hook follows when it has");
        return Ok(window);
    }
    STATE
        .with(|s| s.borrow_mut().as_mut().map(|st| st.install(now)))
        .unwrap_or_else(|| Err("no state".to_owned()))?;
    Ok(window)
}

/// The thread's body: the window, the hook when there is a tray to hook, then the loop until `WM_QUIT`.
pub fn run(args: ThreadArgs, ready: Sender<Ready>) {
    let window = match start_up(&args) {
        Ok(w) => w,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    #[cfg(test)]
    pass(&args.gates.late);
    // SAFETY: no arguments.
    let tid = unsafe { GetCurrentThreadId() };
    let told = ready.send(Ok((window.hwnd.0 as isize, tid)));
    // The starter gave up (it set `cancel` before it dropped its end, and again looks at what we sent): nobody holds this
    // observer, so it ends here, hook and window included. Checked after the send, so a start that came up just as the starter
    // gave up is ended by one side or the other, never left running.
    if told.is_err() || args.cancel.load(Ordering::SeqCst) {
        log::info!("tray observer: the start was given up; the thread ends");
        drop(window);
        return;
    }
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

/// Runs `f` on the thread's state when it exists and is not in use (a message sent to the window inside `follow` finds it
/// borrowed: nothing is done then).
fn with_free_state(f: impl FnOnce(&mut ThreadState)) {
    STATE.with(|s| {
        if let Ok(mut g) = s.try_borrow_mut() {
            if let Some(st) = g.as_mut() {
                f(st);
            }
        }
    });
}

unsafe extern "system" fn observer_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // A panic must not unwind out of a window procedure: the message gets 0 and the host ends (`guarded`).
    guarded(
        "the observer's window procedure",
        LRESULT(0),
        || match msg {
            WM_COPYDATA => on_report(wp, lp),
            WM_APP_FOLLOW => {
                with_free_state(ThreadState::follow);
                LRESULT(0)
            }
            WM_APP_STOP => {
                with_free_state(ThreadState::stop);
                LRESULT(0)
            }
            // SAFETY: default handling of a message of our own window.
            _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
        },
    )
}

/// The bytes of a report, copied out; `None` when it is not one of the hook's (the magic) or is of a size we do not take.
///
/// # Safety
/// `lp` is the `lParam` of a `WM_COPYDATA` the system passed to a window procedure: null, or a valid `COPYDATASTRUCT` whose
/// `lpData` addresses `cbData` readable bytes for the duration of the call.
unsafe fn report_bytes(lp: LPARAM) -> Option<Vec<u8>> {
    let cds = lp.0 as *const COPYDATASTRUCT;
    // SAFETY: as above. The magic and the size are checked before the slice is made.
    unsafe {
        let c = cds.as_ref()?;
        let size = c.cbData as usize;
        if c.dwData != OBSERVED_TRAY_CALL || size == 0 || size > MAX_PAYLOAD || c.lpData.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(c.lpData as *const u8, size).to_vec())
    }
}

/// One report of the hook: the bytes of a call explorer received, and in `wp` the tick the hook read it at and explorer's
/// answer to it ([`filter::unpack_report`]). Its sender is blocked until this returns (the hook runs after explorer's window
/// procedure and before the sender gets its answer): copy the bytes, stamp the call, drop it when it is one of our own
/// forwards, drop it (counted, never applied) when it is **late** (the hook gave up waiting `SEND_TIMEOUT_MS` after it read
/// the call, so the sender may have been answered and its `HICON` freed, and a report that old is no fresh call), parse it, read
/// the picture it carries, hand it to the host. Answers 1 for a report it took (or dropped), 0 for what is not one.
fn on_report(wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: `lp` is the `lParam` of the `WM_COPYDATA` this window procedure got.
    let Some(bytes) = (unsafe { report_bytes(lp) }) else {
        return LRESULT(0);
    };
    // SAFETY: a plain call.
    let now = unsafe { GetTickCount64() };
    let (tick, explorer_held) = filter::unpack_report(wp.0);
    let late = filter::is_late(filter::report_age(now, tick));
    let stamp = stamps::next_stamp();
    let Some((tx, shared)) = STATE.with(|s| {
        s.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|st| (st.tx.clone(), st.shared.clone())))
    }) else {
        // The state is borrowed (a message sent to us inside `follow`) or gone (the thread is ending): this call is lost.
        LOST_BUSY.with(|c| c.set(c.get().saturating_add(1)));
        return LRESULT(0);
    };
    flush_lost(&shared);
    let counters = &shared.counters;
    if own::reported_is_ours(&bytes) {
        counters.own_dropped.fetch_add(1, Ordering::Relaxed);
        return LRESULT(1);
    }
    if late {
        counters.observed_late.fetch_add(1, Ordering::Relaxed);
        return LRESULT(1);
    }
    let sent = match payload::parse(&bytes) {
        Ok(p) => {
            let image = wants_icon(&p).then(|| read_picture(&p)).flatten();
            tx.try_send(Observed::Call {
                stamp,
                packet: Box::new(p),
                image,
                explorer_held,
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

#[cfg(test)]
mod tests;
