//! The hook thread (`docs/window-switching.md` 3.3): a thread of its own that installs the `WH_KEYBOARD_LL` hook and
//! runs a message loop, because Windows calls the hook by sending a message to the thread that installed it.
//!
//! The hook procedure only reads the event, runs the pure machine ([`keys::Machine`]), and posts at most one message to
//! the app window: no allocation, no lock, no window or COM call, no log. A hook that takes longer than the system's
//! limit is removed silently, so the thread also watches for Windows' own switcher appearing and installs the hook
//! again ([`rules::winevent_reinstalls`]). Control is by `PostThreadMessageW`; the thread tells the app when it is ready
//! and when it is gone ([`EV_READY`], [`EV_ENDED`]). Nothing waits for it.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use std::sync::Arc;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadInformation, SetThreadPriority,
    ThreadPowerThrottling, THREAD_POWER_THROTTLING_CURRENT_VERSION,
    THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE,
    THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetClassNameW, GetForegroundWindow, GetMessageW, PeekMessageW, PostMessageW,
    PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, MSG,
    PM_NOREMOVE, WH_KEYBOARD_LL, WM_APP, WM_QUIT, WM_USER,
};

use super::keys::{Cmd, Key, Machine, Post};
use super::rules::{
    is_own_key, key_of, needs_modifiers, plan, winevent_reinstalls, Step, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_SWITCHSTART,
};
use super::{WM_APP_SWITCH, WM_APP_SWITCH_HOOK};

mod decide;
mod keyio;
mod ui;
use decide::settle;
use keyio::{read_modifiers, send_mask_key};
pub use ui::{
    ack, end, fullscreen_mask_in, keys_in_fullscreen, set_front_fullscreen, set_keys_in_fullscreen,
};
use ui::{front_fullscreen, note_fullscreen_mask, ui_state, COUNTERS, LAST_SESSION};

/// The thread has a message queue and runs.
pub const EV_READY: u32 = 1;
/// The thread is done: its hooks are removed. Also posted when it ended on its own (a panic, a queue that could not be
/// made). Exactly once per thread.
pub const EV_ENDED: u32 = 2;

/// Thread messages: read the wanted state again; install the hook again.
const MSG_SYNC: u32 = WM_APP + 1;
const MSG_REINSTALL: u32 = WM_APP + 2;

const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;
/// `HC_ACTION`: the hook code of a real event.
const HC_ACTION: i32 = 0;

// --- starting and stopping ---------------------------------------------------------------------------------------------

/// Where the thread tells the app about itself: `(generation, event)`.
pub type Notify = Arc<dyn Fn(u64, u32) + Send + Sync>;

/// What starting the thread needs.
#[derive(Clone)]
pub struct Options {
    /// Install the keyboard hook. `false` (tests): the thread runs its loop and its lifecycle, and touches no hook.
    pub hook: bool,
    /// Where the lifecycle events go. `None`: [`WM_APP_SWITCH_HOOK`] to the app window.
    pub notify: Option<Notify>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            hook: true,
            notify: None,
        }
    }
}

/// What the handle and the thread share.
struct Shared {
    /// The thread, once its message queue exists (0 before).
    tid: AtomicU32,
    /// A stop was asked for (it may come before the queue exists).
    quit: AtomicBool,
    /// The hook is wanted installed.
    want_hook: AtomicBool,
}

/// A running thread: what the app holds.
pub struct Handle {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Handle {
    /// The hook is (not) wanted installed now. The thread installs or removes it in its own turn.
    pub fn set_hook(&self, want: bool) {
        self.shared.want_hook.store(want, Ordering::SeqCst);
        self.nudge(MSG_SYNC);
    }

    /// Install the hook again (it may have been removed silently). Nothing when it is not wanted.
    pub fn reinstall(&self) {
        self.nudge(MSG_REINSTALL);
    }

    /// Asks the thread to end: it removes its hooks, then tells the app ([`EV_ENDED`]). Nothing waits here. A stop asked
    /// for before the queue exists is carried out once it does.
    pub fn quit(&self) {
        // The thread reads `quit` after it stores `tid`, and this reads `tid` after it stores `quit`: one of them sees
        // the other, so the stop is never lost.
        self.shared.quit.store(true, Ordering::SeqCst);
        self.nudge(WM_QUIT);
    }

    /// The thread has run to its end (also when its `EV_ENDED` post was lost).
    pub fn finished(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| t.is_finished())
    }

    fn nudge(&self, msg: u32) {
        let tid = self.shared.tid.load(Ordering::SeqCst);
        if tid != 0 {
            // SAFETY: a plain post to a thread id; a thread that is gone fails harmlessly.
            let _ = unsafe { PostThreadMessageW(tid, msg, WPARAM(0), LPARAM(0)) };
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // A handle dropped without a stop must not leave a thread with a hook behind.
        self.quit();
    }
}

/// Starts the thread and returns at once. `gen` names it in the events it posts; `want_hook`: whether the hook is wanted
/// installed from the start.
pub fn spawn(gen: u64, opts: Options, want_hook: bool) -> Result<Handle, String> {
    let shared = Arc::new(Shared {
        tid: AtomicU32::new(0),
        quit: AtomicBool::new(false),
        want_hook: AtomicBool::new(want_hook),
    });
    let for_thread = shared.clone();
    let thread = std::thread::Builder::new()
        .name("dbb-switch-hook".into())
        .spawn(move || run(gen, opts, for_thread))
        .map_err(|e| format!("switcher hook thread: {e}"))?;
    Ok(Handle {
        shared,
        thread: Some(thread),
    })
}

fn post_to_app(gen: u64, ev: u32) {
    let app = crate::msgs::app_hwnd();
    if app != 0 {
        // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(app as *mut c_void)),
                WM_APP_SWITCH_HOOK,
                WPARAM(gen as usize),
                LPARAM(ev as isize),
            )
        };
    }
}

/// Tells the app the thread is done, whichever way it ends (a panic that unwinds included).
struct EndedOnDrop {
    gen: u64,
    notify: Notify,
}

impl Drop for EndedOnDrop {
    fn drop(&mut self) {
        (self.notify)(self.gen, EV_ENDED);
    }
}

fn run(gen: u64, opts: Options, shared: Arc<Shared>) {
    let notify: Notify = opts.notify.clone().unwrap_or_else(|| Arc::new(post_to_app));
    let _ended = EndedOnDrop {
        gen,
        notify: notify.clone(),
    };
    // Make the message queue, so posts to this thread are kept; then say where it is.
    let mut msg = MSG::default();
    // SAFETY: a plain call; `PM_NOREMOVE` only makes the queue.
    let _ = unsafe { PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE) };
    // SAFETY: a plain call.
    shared
        .tid
        .store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
    if opts.hook {
        boost_thread();
        MACHINE.set(Machine::new(LAST_SESSION.load(Ordering::Acquire)));
    }
    HOOKS.with(|h| h.borrow_mut().enabled = opts.hook);
    if !shared.quit.load(Ordering::SeqCst) {
        notify(gen, EV_READY);
        apply(&shared, false);
        message_loop(&shared);
    }
    // Remove the hooks before the end is announced.
    HOOKS.with(|h| h.borrow_mut().remove_all());
    log::debug!(
        "switcher hook thread {gen}: ends; events {}, swallowed {}, posts {}, post failures {}, mask keys {} ({} failed), reinstalls {}",
        COUNTERS.events.load(Ordering::Relaxed),
        COUNTERS.swallowed.load(Ordering::Relaxed),
        COUNTERS.posts.load(Ordering::Relaxed),
        COUNTERS.post_failures.load(Ordering::Relaxed),
        COUNTERS.masks.load(Ordering::Relaxed),
        COUNTERS.mask_failures.load(Ordering::Relaxed),
        COUNTERS.reinstalls.load(Ordering::Relaxed),
    );
}

fn message_loop(shared: &Shared) {
    let mut msg = MSG::default();
    loop {
        // SAFETY: `msg` outlives the call. The loop runs the hook's own deliveries inside this call.
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if got.0 <= 0 || shared.quit.load(Ordering::SeqCst) {
            break;
        }
        match msg.message {
            MSG_SYNC => apply(shared, false),
            MSG_REINSTALL => apply(shared, true),
            _ => {}
        }
    }
}

/// Makes the hooks as `shared` says. `force`: install the keyboard hook again.
fn apply(shared: &Shared, force: bool) {
    let want = shared.want_hook.load(Ordering::SeqCst);
    HOOKS.with(|h| h.borrow_mut().apply(want, force));
}

/// A key press must reach the hook promptly even on a busy or efficiency-mode system.
fn boost_thread() {
    // SAFETY: plain calls on the current thread; `state` outlives the call.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let state = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: 0,
        };
        let _ = SetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            &state as *const _ as *const c_void,
            std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

// --- the hooks of this thread ------------------------------------------------------------------------------------------

thread_local! {
    /// The machine the procedure runs: only this thread's procedure touches it.
    static MACHINE: Cell<Machine> = const { Cell::new(Machine::new(0)) };
    static HOOKS: RefCell<Hooks> = const { RefCell::new(Hooks::new()) };
}

/// What this thread holds: the keyboard hook and the two WinEvent hooks that tell when Windows' switcher ran.
struct Hooks {
    enabled: bool,
    keyboard: Option<HHOOK>,
    events: [Option<HWINEVENTHOOK>; 2],
}

impl Hooks {
    const fn new() -> Self {
        Self {
            enabled: false,
            keyboard: None,
            events: [None, None],
        }
    }

    fn apply(&mut self, want: bool, force: bool) {
        if !self.enabled {
            return;
        }
        match plan(want, self.keyboard.is_some(), force) {
            Step::Nothing => {}
            Step::Install => {
                self.install_keyboard();
                // The events only matter while the hook is held.
                if self.keyboard.is_some() {
                    self.install_events();
                }
            }
            Step::Uninstall => self.remove_all(),
            Step::Reinstall => {
                self.remove_keyboard();
                self.install_keyboard();
                COUNTERS.reinstalls.fetch_add(1, Ordering::Relaxed);
                crate::trace::count("switch-reinstall", 0);
                log::debug!("switcher hook: installed again");
            }
        }
    }

    fn install_keyboard(&mut self) {
        // SAFETY: a plain call; null asks for this process's module.
        let module = unsafe { GetModuleHandleW(None) }.map(HINSTANCE::from).ok();
        // SAFETY: `ll_proc` is a plain function that never unwinds into Windows.
        match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_proc), module, 0) } {
            Ok(h) => {
                // No session can be open on a hook that was just made.
                let mut m = MACHINE.get();
                m.reset();
                MACHINE.set(m);
                self.keyboard = Some(h);
                log::debug!("switcher hook: installed");
            }
            Err(e) => {
                log::warn!("switcher hook: SetWindowsHookExW failed: {e}; Windows' Alt+Tab stays")
            }
        }
    }

    fn remove_keyboard(&mut self) {
        if let Some(h) = self.keyboard.take() {
            // SAFETY: the handle came from `SetWindowsHookExW` on this thread. Failing (Windows took it) is harmless.
            let _ = unsafe { UnhookWindowsHookEx(h) };
        }
    }

    fn install_events(&mut self) {
        for (slot, event) in self
            .events
            .iter_mut()
            .zip([EVENT_SYSTEM_SWITCHSTART, EVENT_SYSTEM_FOREGROUND])
        {
            if slot.is_some() {
                continue;
            }
            // SAFETY: out of context: the callback runs on this thread between two messages. Our own windows skipped.
            let h = unsafe {
                SetWinEventHook(
                    event,
                    event,
                    None,
                    Some(on_winevent),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if h.is_invalid() {
                log::warn!("switcher hook: no WinEvent hook for event {event:#x}");
            } else {
                *slot = Some(h);
            }
        }
    }

    fn remove_all(&mut self) {
        self.remove_keyboard();
        for slot in &mut self.events {
            if let Some(h) = slot.take() {
                // SAFETY: the handle came from `SetWinEventHook` on this thread.
                let _ = unsafe { UnhookWinEvent(h) };
            }
        }
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        self.remove_all();
    }
}

// --- the keyboard hook -------------------------------------------------------------------------------------------------

unsafe extern "system" fn ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // A panic must not unwind into Windows: it would abort the process. A panic passes the key on.
    if code == HC_ACTION && catch_unwind(AssertUnwindSafe(|| on_key(lparam))).unwrap_or(false) {
        return LRESULT(1);
    }
    // SAFETY: forwarding the call this procedure got.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// One keyboard event. `true`: swallow it. Under 50 us: the machine, at most one post.
fn on_key(lparam: LPARAM) -> bool {
    let app = crate::msgs::app_hwnd();
    if app == 0 {
        // Nobody to show a switcher: Alt+Tab stays Windows'.
        return false;
    }
    // SAFETY: for `HC_ACTION` Windows passes a pointer to a `KBDLLHOOKSTRUCT` valid for this call.
    let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
    let flags = kb.flags.0;
    let mods = if needs_modifiers(kb.vkCode, flags) {
        read_modifiers()
    } else {
        (false, false, false)
    };
    let mut machine = MACHINE.get();
    let key = Key {
        injected: is_own_key(flags, kb.dwExtraInfo, dbb_activate::injecting()),
        ..key_of(kb.vkCode, flags, kb.time, mods)
    };
    let verdict = machine.step(key, ui_state());
    COUNTERS.events.fetch_add(1, Ordering::Relaxed);
    let post_ok = verdict.post.map(|post| {
        let ok = send(app, post);
        if ok && matches!(post.cmd, Cmd::Open { .. }) {
            LAST_SESSION.store(post.session, Ordering::Release);
        }
        ok
    });
    let over_fullscreen = front_fullscreen();
    let out = settle(verdict, post_ok, over_fullscreen, keys_in_fullscreen());
    if out.reset {
        // The UI cannot be told: let Windows have this Alt+Tab.
        machine.reset();
    }
    MACHINE.set(machine);
    if out.swallow {
        COUNTERS.swallowed.fetch_add(1, Ordering::Relaxed);
        if out.mask {
            if over_fullscreen {
                note_fullscreen_mask(verdict.post.map_or(0, |p| p.session));
            }
            // After the machine is stored: the two events this sends come back through this procedure (and are skipped).
            send_mask_key();
        }
    }
    out.swallow
}

fn send(app: isize, post: Post) -> bool {
    let (w, l) = post.encode();
    // SAFETY: a plain call; a window that is gone makes it fail.
    let ok = unsafe {
        PostMessageW(
            Some(HWND(app as *mut c_void)),
            WM_APP_SWITCH,
            WPARAM(w),
            LPARAM(l),
        )
    }
    .is_ok();
    let counter = if ok {
        &COUNTERS.posts
    } else {
        &COUNTERS.post_failures
    };
    counter.fetch_add(1, Ordering::Relaxed);
    ok
}

// --- Windows' own switcher appeared ------------------------------------------------------------------------------------

/// Set once the class of the foreground at a Windows Alt+Tab was logged (desktop check 10 of the spec).
static CLASS_LOGGED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn on_winevent(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| winevent(event, hwnd)));
}

fn winevent(event: u32, hwnd: HWND) {
    crate::trace::count("switch-winevent", event);
    let class = (event == EVENT_SYSTEM_FOREGROUND).then(|| class_of(hwnd));
    if event == EVENT_SYSTEM_SWITCHSTART && !CLASS_LOGGED.swap(true, Ordering::Relaxed) {
        // SAFETY: a plain call.
        let front = class_of(unsafe { GetForegroundWindow() });
        log::info!(
            "switcher hook: Windows' own switcher started; the foreground class is {front:?}"
        );
    }
    if winevent_reinstalls(event, class.as_deref()) {
        // The hook is not in use here (this is a message of the loop), so the borrow is free.
        HOOKS.with(|h| {
            if let Ok(mut h) = h.try_borrow_mut() {
                h.apply(true, true);
            }
        });
    }
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: `buf` outlives the call; an invalid window gives 0.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..usize::try_from(n).unwrap_or(0)])
}

#[cfg(test)]
mod tests;
