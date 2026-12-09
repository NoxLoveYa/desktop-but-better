//! The hook thread (`docs/window-switching.md` 3.3, `docs/start-launcher.md` 2.8): a thread of its own that installs the
//! `WH_KEYBOARD_LL` hook and runs a message loop, because Windows calls the hook by sending a message to the thread that
//! installed it. One hook serves the Alt+Tab switcher and the launcher's Win key machine.
//!
//! The hook procedure ([`proc`]) only reads the event, runs the pure machines ([`keys::Machine`] for the switcher,
//! `dbb_launcher::winkey::Machine` for the launcher, in that order of [`decide::run_in_order`]) and posts at most one
//! message per machine to the app window: no allocation, no lock, no window or COM call, no log. A hook that takes longer
//! than the system's limit is removed silently, so the thread also watches for Windows' own switcher (or Start) appearing
//! and installs the hook again ([`rules::winevent_reinstalls`], [`rules::start_reinstalls`]). Control is by
//! `PostThreadMessageW`; the thread tells the app when it is ready and when it is gone ([`EV_READY`], [`EV_ENDED`]).
//! Nothing waits for it.
//!
//! * [`launch`]: the Win machine's glue (posts, timer, replay); [`mouse`]: the scoped mouse hook; [`hooks`]: the hooks
//!   the thread holds; [`proc`]: the keyboard procedure; [`cmd`], [`replay`], [`winstate`], [`decide`]: pure.

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use std::sync::Arc;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadInformation, SetThreadPriority,
    ThreadPowerThrottling, THREAD_POWER_THROTTLING_CURRENT_VERSION,
    THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE,
    THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, PeekMessageW, PostMessageW, PostThreadMessageW, KBDLLHOOKSTRUCT, MSG, PM_NOREMOVE,
    WM_APP, WM_QUIT, WM_TIMER, WM_USER,
};

use super::keys::{Cmd, Key, Machine, Post};
use super::rules::{key_of, needs_modifiers};
use super::{WM_APP_SWITCH, WM_APP_SWITCH_HOOK};

mod cmd;
mod decide;
mod hooks;
mod keyio;
mod launch;
mod mouse;
mod proc;
mod replay;
mod ui;
mod winmask;
mod winstate;
use decide::{settle, Part};
use hooks::HOOKS;
use keyio::read_modifiers;
pub use keyio::sticky_keys_on;
pub(super) use ui::set_switcher_active;
pub use ui::{
    ack, end, fullscreen_mask_in, keys_in_fullscreen, set_front_fullscreen, set_keys_in_fullscreen,
    set_launcher_active,
};
use ui::{
    front_fullscreen, note_fullscreen_mask, switcher_active, ui_state, COUNTERS, HOOK_TID,
    LAST_SESSION, LAUNCHER_ACKED, LAUNCHER_PANEL,
};

// --- what the app and the panel call (`docs/start-launcher.md` 2.9, 11.4 L10) ----------------------------------------------

/// The launcher's panel opened or closed (a Win tap closes an open panel).
pub fn set_launcher_panel_open(open: bool) {
    LAUNCHER_PANEL.store(open, Ordering::Release);
}

/// The UI took open number `seq` (also one it ignored as too old).
pub fn ack_launcher(seq: u32) {
    LAUNCHER_ACKED.store(seq, Ordering::Release);
}

/// Open number `seq` is over for the keys the hook held: posts `FLUSH` to the hook thread, which replays them in its own
/// loop. `to_panel`: the panel took the foreground, so the keys reach it; only then are they replayed over a fullscreen
/// app. Any other reason (the foreground was refused, the panel did not open, the open was turned down or was a toggle
/// that closed it) passes `false`: the keys may reach whoever is in front, so over a fullscreen app they are dropped.
/// A flush of an earlier open is ignored by the machine.
pub fn flush_typeahead(seq: u32, to_panel: bool) {
    post_thread(
        HOOK_TID.load(Ordering::Acquire),
        MSG_FLUSH,
        cmd::encode_flush(seq, to_panel),
    );
}

/// The command and the tick of a [`crate::switcher::WM_APP_LAUNCHER`] message (`wParam`, `lParam`).
pub fn decode_launcher(wparam: usize, lparam: isize) -> (dbb_launcher::winkey::Cmd, u32) {
    cmd::decode(wparam, lparam)
}

/// The thread has a message queue and runs.
pub const EV_READY: u32 = 1;
/// The thread is done: its hooks are removed. Also posted when it ended on its own (a panic, a queue that could not be
/// made). Exactly once per thread.
pub const EV_ENDED: u32 = 2;

/// Thread messages: read the wanted state again; install the hook again; replay the held keys of the open numbered
/// `wParam` (`FLUSH`; its bit 32 says the panel has the foreground); install and remove the scoped mouse hook
/// (`ARM_MOUSE`, `DISARM_MOUSE`); log `wParam` keys that could not be replayed.
const MSG_SYNC: u32 = WM_APP + 1;
const MSG_REINSTALL: u32 = WM_APP + 2;
const MSG_FLUSH: u32 = WM_APP + 3;
const MSG_ARM_MOUSE: u32 = WM_APP + 4;
const MSG_DISARM_MOUSE: u32 = WM_APP + 5;
const MSG_LOST: u32 = WM_APP + 6;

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
        post_thread(self.shared.tid.load(Ordering::SeqCst), msg, 0);
    }

    /// The `FLUSH` of open number `seq` to this thread (tests; the app posts it with [`flush_typeahead`]).
    #[cfg(test)]
    fn flush(&self, seq: u32) {
        post_thread(
            self.shared.tid.load(Ordering::SeqCst),
            MSG_FLUSH,
            cmd::encode_flush(seq, false),
        );
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // A handle dropped without a stop must not leave a thread with a hook behind.
        self.quit();
    }
}

/// A plain post to a thread id (0: none); a thread that is gone fails harmlessly.
fn post_thread(tid: u32, msg: u32, wparam: usize) -> bool {
    if tid == 0 {
        return false;
    }
    // SAFETY: a plain post to a thread id.
    unsafe { PostThreadMessageW(tid, msg, WPARAM(wparam), LPARAM(0)) }.is_ok()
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
    let tid = unsafe { GetCurrentThreadId() };
    shared.tid.store(tid, Ordering::SeqCst);
    HOOK_TID.store(tid, Ordering::Release);
    if opts.hook {
        boost_thread();
        MACHINE.set(Machine::new(LAST_SESSION.load(Ordering::Acquire)));
        SWITCHER_SEEN.set(switcher_active());
        launch::reset();
    }
    HOOKS.with(|h| h.borrow_mut().enabled = opts.hook);
    if !shared.quit.load(Ordering::SeqCst) {
        notify(gen, EV_READY);
        apply(&shared, false);
        message_loop(&shared);
    }
    // Remove the hooks before the end is announced.
    HOOKS.with(|h| h.borrow_mut().remove_all());
    let _ = HOOK_TID.compare_exchange(tid, 0, Ordering::AcqRel, Ordering::Acquire);
    log::debug!(
        "keyboard hook thread {gen}: ends; events {}, swallowed {}, posts {}, post failures {}, mask keys {} ({} failed), reinstalls {}; launcher posts {} ({} failed), replayed {}, lost {}, flushes {}",
        COUNTERS.events.load(Ordering::Relaxed),
        COUNTERS.swallowed.load(Ordering::Relaxed),
        COUNTERS.posts.load(Ordering::Relaxed),
        COUNTERS.post_failures.load(Ordering::Relaxed),
        COUNTERS.masks.load(Ordering::Relaxed),
        COUNTERS.mask_failures.load(Ordering::Relaxed),
        COUNTERS.reinstalls.load(Ordering::Relaxed),
        COUNTERS.launcher_posts.load(Ordering::Relaxed),
        COUNTERS.launcher_post_failures.load(Ordering::Relaxed),
        COUNTERS.replayed.load(Ordering::Relaxed),
        COUNTERS.lost.load(Ordering::Relaxed),
        COUNTERS.flushes.load(Ordering::Relaxed),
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
            MSG_SYNC => {
                note_switcher_flag(switcher_active());
                apply(shared, false);
                launch::on_sync();
            }
            MSG_REINSTALL => apply(shared, true),
            MSG_FLUSH => {
                let (seq, to_panel) = cmd::decode_flush(msg.wParam.0);
                launch::on_flush(seq, to_panel);
            }
            MSG_ARM_MOUSE => mouse::arm(),
            MSG_DISARM_MOUSE => mouse::remove(),
            MSG_LOST => launch::on_lost(msg.wParam.0),
            WM_TIMER => launch::on_timer(msg.wParam.0),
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

// --- the switcher's half of the procedure ------------------------------------------------------------------------------

thread_local! {
    /// The switcher machine the procedure runs: only this thread's procedure touches it.
    static MACHINE: Cell<Machine> = const { Cell::new(Machine::new(0)) };
    /// The switcher's flag as the last `MSG_SYNC` saw it.
    static SWITCHER_SEEN: Cell<bool> = const { Cell::new(false) };
}

/// The switcher machine goes back to `Idle` (no session can be open on a hook that was just installed, or on a machine
/// that did not run).
fn reset_switcher_machine() {
    let mut m = MACHINE.get();
    m.reset();
    MACHINE.set(m);
}

/// The procedure and `MSG_SYNC` read the switcher's flag. A machine that did not run while the flag was off (the launcher alone held the
/// hook) may still hold the session it had when the flag went off: it must not swallow keys for it once the flag is on.
fn note_switcher_flag(on: bool) {
    if SWITCHER_SEEN.replace(on) != on && on {
        reset_switcher_machine();
    }
}

/// The switcher machine for one event (`kb`, with `flags` its flags): the machine, its post and what to swallow. Under
/// 50 us: the machine, at most one post.
fn switcher_part(app: isize, kb: &KBDLLHOOKSTRUCT, flags: u32) -> Part {
    let mods = if needs_modifiers(kb.vkCode, flags) {
        read_modifiers()
    } else {
        (false, false, false)
    };
    let mut machine = MACHINE.get();
    // An own tagged key never gets here (`decide::run_in_order`): the machine is not told it is injected.
    let key: Key = key_of(kb.vkCode, flags, kb.time, mods);
    let verdict = machine.step(key, ui_state());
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
    if out.swallow && out.mask && over_fullscreen {
        note_fullscreen_mask(verdict.post.map_or(0, |p| p.session));
    }
    Part {
        swallow: out.swallow,
        mask: out.swallow && out.mask,
    }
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

#[cfg(test)]
mod tests;
