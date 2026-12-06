//! The tray (notification area) host, option T1 of docs/shell-design.md 6.5, behind `top_bar.tray` (off by default).
//!
//! ```text
//! host.rs    the Win32 side: a thread with a Shell_TrayWnd window, forwarding to explorer's, icons, process waits, z-order
//! icons.rs   HICON to RGBA, and the picture cache
//! model.rs   the icons as pure data (table of dbb_win::tray, pictures, processes)
//! mod.rs     the API of the UI (sync, snapshot, deliver), the lifecycle of the host, the callbacks to apps
//! ```
//!
//! With the setting on, the host's window exists and `TaskbarCreated` was posted, so apps re-add their icons to whoever
//! answers first, which is us; every call is handed on to explorer, so explorer's (hidden) tray stays complete and turning
//! the setting off, or a crash, puts the icons back in it: the host posts `TaskbarCreated` again after its window is gone,
//! and the guard does it when the whole UI process died (`DBB_TRAY_HOSTING`).
//!
//! The UI never waits for explorer or for an app: it reads copies of the model ([`snapshot`]) and posts the callbacks
//! ([`deliver`], `PostMessage`). The host's thread posts [`crate::msgs::WM_APP_TRAY`] when what the popover shows changed.
//! Starting and stopping the host do not wait either: [`sync`] only asks, the thread posts [`crate::msgs::WM_APP_TRAY_HOST`]
//! when its window exists and when it is gone, and [`on_host_event`] (the UI's handler of it) moves the lifecycle on. Only the
//! end of the process waits, bounded ([`shutdown`]).

pub mod host;
mod icons;
pub mod model;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use dbb_win::tray::payload::Packet;
use dbb_win::tray::table::{
    callback_params, event_name, NIN_POPUPCLOSE, NIN_POPUPOPEN, WM_MOUSEMOVE,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetClassNameW, GetShellWindow, GetWindowThreadProcessId, IsWindow,
    PostMessageW, ASFW_ANY,
};

pub use model::IconView;
use model::{Applied, Image, Model};

static MODEL: LazyLock<Mutex<Model>> = LazyLock::new(|| Mutex::new(Model::default()));
static CTRL: Mutex<Controller> = Mutex::new(Controller {
    life: Lifecycle::new(),
    handle: None,
});
/// The host's window exists and it is not being closed (what [`hosting`] answers without a lock).
static HOSTING: AtomicBool = AtomicBool::new(false);
/// A host thread exists (set before it is started, cleared once the lifecycle has seen it end): `FindWindow("Shell_TrayWnd")`
/// may return its window, so this process's app bar calls go to explorer's window directly (`appbar::call`).
static HOST_THREAD: AtomicBool = AtomicBool::new(false);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The process of the shell window (explorer): the owner of explorer's own icons (0: no shell window).
fn shell_pid() -> u32 {
    let mut pid = 0;
    // SAFETY: plain calls; `pid` is a live local.
    unsafe {
        let shell = GetShellWindow();
        if !shell.0.is_null() {
            GetWindowThreadProcessId(shell, Some(&mut pid));
        }
    }
    pid
}

/// The model, told which process is explorer so its own volume icon is left out of every list and count
/// ([`model::is_explorer_volume`]).
fn model() -> MutexGuard<'static, Model> {
    let mut m = lock(&MODEL);
    m.set_explorer_pid(shell_pid());
    m.set_shell_window_check(is_shell_icon_window);
    m
}

/// Whether window `h` is one of explorer's system-icon windows ([`model::is_explorer_icon_class`]): the second signal of
/// the volume rule. A window that is gone has no class: not one.
fn is_shell_icon_window(h: isize) -> bool {
    let mut class = [0u16; 64];
    // SAFETY: `class` is a live buffer; any handle value is accepted.
    let n = unsafe { GetClassNameW(HWND(h as *mut _), &mut class) };
    n > 0 && model::is_explorer_icon_class(&String::from_utf16_lossy(&class[..n as usize]))
}

// --- the model, for the host's thread ------------------------------------------------------------------------------------

/// One parsed call, from a window of process `pid`. Another process than an icon's owner is asked about only when it calls
/// (the owner may be gone: then it gives the icon up).
pub(crate) fn apply(p: &Packet, image: Option<Arc<Image>>, pid: u32) -> Applied {
    model().apply(p, image, pid, &host::process_alive)
}

/// The process `pid` ended. `true` when the visible list changed.
pub(crate) fn remove_pid(pid: u32) -> bool {
    model().remove_pid(pid)
}

/// The host ended: no icon is held any more. The UI is told (the chevron goes).
pub(crate) fn clear_model() {
    lock(&MODEL).clear();
    crate::msgs::post_tray();
}

// --- the model, for the UI thread ---------------------------------------------------------------------------------------

fn window_alive(h: isize) -> bool {
    // SAFETY: `IsWindow` accepts any handle value.
    unsafe { IsWindow(Some(HWND(h as *mut _))) }.as_bool()
}

/// How many icons are visible now and have a window (the host's tests read it).
#[cfg(test)]
pub fn visible_count() -> usize {
    model().visible_count(window_alive)
}

/// The visible icons, in the order apps added them, after the ones whose window is gone were removed (`IsWindow`).
pub fn snapshot() -> Vec<IconView> {
    let mut m = model();
    if m.prune(window_alive) {
        crate::msgs::post_tray();
    }
    m.views()
}

/// The host's window exists and is not being closed.
pub fn hosting() -> bool {
    HOSTING.load(Ordering::Acquire)
}

/// A host thread exists or is about to (starting, running, closing): this process's own app bar calls must not go through
/// `SHAppBarMessage` (see `appbar`).
pub fn direct_app_bars() -> bool {
    HOST_THREAD.load(Ordering::Acquire)
}

// --- the lifecycle ---------------------------------------------------------------------------------------------------------

/// What the controller must do with the host's thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// Start the thread of host `gen` (it makes the window itself and tells the UI).
    Start { gen: u64, skip: Vec<u32> },
    /// Ask the thread of host `gen` to end (it tells the UI when it has).
    Close { gen: u64 },
}

/// What a step of the lifecycle asks for.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub cmds: Vec<Cmd>,
    /// `Some(on)`: tell the guard (`DBB_TRAY_HOSTING`) that this process owns (`true`) or no longer owns (`false`) a
    /// `Shell_TrayWnd`. It follows the window, not the setting: on from the moment the window exists, off once it is gone.
    pub guard: Option<bool>,
}

/// The one host thread there is: its generation, whether its window exists, whether it was asked to close.
#[derive(Debug)]
struct Cur {
    gen: u64,
    ready: bool,
    closing: bool,
}

/// `top_bar.tray` as the lifecycle sees it (pure: the events come in, the commands go out). At most one thread exists: the
/// window class cannot be registered twice. A start while the old one is closing waits for its end; a stop while one starts
/// closes it as soon as it can.
#[derive(Debug)]
pub struct Lifecycle {
    want: bool,
    skip: Vec<u32>,
    next_gen: u64,
    cur: Option<Cur>,
}

impl Lifecycle {
    pub const fn new() -> Self {
        Self {
            want: false,
            skip: Vec::new(),
            next_gen: 0,
            cur: None,
        }
    }

    /// A host that runs and is not being closed: apps hear us and the popover has something to show.
    pub fn hosting(&self) -> bool {
        self.cur.as_ref().is_some_and(|c| c.ready && !c.closing)
    }

    /// A host's thread exists (starting, running or closing).
    fn running(&self) -> bool {
        self.cur.is_some()
    }

    fn start(&mut self) -> Cmd {
        self.next_gen += 1;
        self.cur = Some(Cur {
            gen: self.next_gen,
            ready: false,
            closing: false,
        });
        Cmd::Start {
            gen: self.next_gen,
            skip: self.skip.clone(),
        }
    }

    /// Makes the host match `want`: starts a thread when one should run and none does, asks the one that runs to close when it
    /// should not, does nothing otherwise. A thread that is closing and wanted again is started anew when it has ended.
    /// Nothing waits.
    pub fn sync(&mut self, want: bool, skip: &[u32]) -> Step {
        self.want = want;
        self.skip = skip.to_vec();
        let mut step = Step::default();
        match self.cur.as_mut() {
            None if want => step.cmds.push(self.start()),
            Some(c) if !want && !c.closing => {
                c.closing = true;
                step.cmds.push(Cmd::Close { gen: c.gen });
            }
            _ => {}
        }
        step
    }

    /// The window of host `gen` exists. The guard is told even when the host is being closed: the window is there until the
    /// thread ends.
    pub fn on_ready(&mut self, gen: u64) -> Step {
        match self.cur.as_mut() {
            Some(c) if c.gen == gen && !c.ready => {
                c.ready = true;
                Step {
                    cmds: Vec::new(),
                    guard: Some(true),
                }
            }
            _ => Step::default(),
        }
    }

    /// The thread of host `gen` is done (also a thread that could not make its window). A host that ended without being asked
    /// is not started again by itself (a host that cannot start would loop): the lifecycle is off until the next `sync`; one
    /// that was closed and is wanted again is started now.
    pub fn on_ended(&mut self, gen: u64) -> Step {
        let Some(c) = self.cur.take_if(|c| c.gen == gen) else {
            return Step::default();
        };
        let mut step = Step {
            cmds: Vec::new(),
            guard: c.ready.then_some(false),
        };
        if !c.closing {
            log::warn!(
                "tray host: the thread ended without being asked ({})",
                if c.ready {
                    "after its window existed"
                } else {
                    "no window was made"
                }
            );
        } else if self.want {
            step.cmds.push(self.start());
        }
        step
    }

    /// The process is ending: the host that runs is asked to close, and nothing is started again.
    pub fn shutdown(&mut self) -> Step {
        self.sync(false, &[])
    }
}

impl Default for Lifecycle {
    fn default() -> Self {
        Self::new()
    }
}

/// The lifecycle and the handle of the thread it names.
struct Controller {
    life: Lifecycle,
    handle: Option<(u64, host::HostHandle)>,
}

impl Controller {
    /// Carries out what the lifecycle asked for. Starting a thread does not wait for its window.
    fn run(&mut self, cmds: Vec<Cmd>) {
        for cmd in cmds {
            match cmd {
                Cmd::Start { gen, skip } => {
                    // Before the thread can make its window: no app bar call may reach it through `FindWindow`.
                    HOST_THREAD.store(true, Ordering::Release);
                    match host::spawn(
                        gen,
                        host::Options {
                            skip_pids: skip,
                            ..host::Options::default()
                        },
                    ) {
                        Ok(h) => self.handle = Some((gen, h)),
                        Err(e) => {
                            log::warn!("tray host: {e}");
                            let step = self.life.on_ended(gen);
                            self.run(step.cmds);
                        }
                    }
                }
                Cmd::Close { gen } => {
                    if let Some((g, h)) = &self.handle {
                        if *g == gen {
                            h.close();
                        }
                    }
                }
            }
        }
        HOSTING.store(self.life.hosting(), Ordering::Release);
        HOST_THREAD.store(self.life.running(), Ordering::Release);
    }

    /// Lets go of the handle of host `gen` (its thread has ended or is about to).
    fn forget(&mut self, gen: u64) {
        if self.handle.as_ref().is_some_and(|(g, _)| *g == gen) {
            self.handle = None;
        }
    }

    /// The thread's `EV_ENDED` post may be lost (the UI's queue was full, the post failed): a thread that is finished while
    /// the lifecycle still counts it is taken as ended, so the setting can start a new one and the guard is told. A late
    /// `EV_ENDED` of it finds nothing to do ([`Lifecycle::on_ended`] knows the generation).
    fn reap(&mut self) -> Step {
        let Some(gen) = unseen_end(self.handle.as_ref().map(|(g, h)| (*g, h.finished()))) else {
            return Step::default();
        };
        log::warn!(
            "tray host {gen}: its thread is finished and the UI was not told; taking it as ended"
        );
        self.forget(gen);
        self.life.on_ended(gen)
    }
}

/// The generation whose thread has ended without the lifecycle hearing of it: `handle` is the handle's generation and whether
/// its thread is finished (pure: the decision of [`Controller::reap`]).
fn unseen_end(handle: Option<(u64, bool)>) -> Option<u64> {
    handle.and_then(|(gen, finished)| finished.then_some(gen))
}

/// Starts or stops the host to match `top_bar.tray` (`want`). `skip_pids`: processes the `TaskbarCreated` broadcast leaves
/// out besides this one (the guard). Called from the UI thread; it only asks: the thread makes its window, and the UI hears
/// of it through [`on_host_event`]. Turning the setting off hides the icons at once. `Some(on)`: tell the guard
/// `DBB_TRAY_HOSTING` (a host whose end was never announced was found, and a new one may have been started).
pub fn sync(want: bool, skip_pids: &[u32]) -> Option<bool> {
    let guard = {
        let mut c = lock(&CTRL);
        let reaped = c.reap();
        c.run(reaped.cmds);
        let step = c.life.sync(want, skip_pids);
        c.run(step.cmds);
        step.guard.or(reaped.guard)
    };
    if !want {
        // The icons are gone from the UI now, whatever the thread is still doing.
        lock(&MODEL).clear();
    }
    guard
}

/// The host's thread said something ([`crate::msgs::WM_APP_TRAY_HOST`]): `ev` is [`host::EV_READY`] or [`host::EV_ENDED`] of
/// host `gen`. `Some(on)`: tell the guard `DBB_TRAY_HOSTING`.
pub fn on_host_event(gen: u64, ev: u32) -> Option<bool> {
    let mut c = lock(&CTRL);
    let reaped = c.reap();
    c.run(reaped.cmds);
    let step = match ev {
        host::EV_READY => c.life.on_ready(gen),
        host::EV_ENDED => {
            c.forget(gen);
            c.life.on_ended(gen)
        }
        _ => return reaped.guard,
    };
    c.run(step.cmds);
    step.guard.or(reaped.guard)
}

/// The UI ends: a running host is asked to close and its thread waited for, at most [`host::STOP_WAIT`] (the process is going
/// away: the apps must hear `TaskbarCreated` before it is gone). `true` when no host thread is left, so the guard may be told
/// `DBB_TRAY_HOSTING` 0; `false` when it did not end in time: the guard keeps 1 and tells the apps if this process goes.
pub fn shutdown() -> bool {
    let mut c = lock(&CTRL);
    let step = c.life.shutdown();
    c.run(step.cmds);
    let gone = match c.handle.as_mut() {
        None => true,
        Some((gen, h)) => {
            let gen = *gen;
            if h.wait(host::STOP_WAIT) {
                c.forget(gen);
                c.life.on_ended(gen);
                true
            } else {
                log::warn!("tray host: its thread did not end in {:?}; the guard tells the apps if this process dies", host::STOP_WAIT);
                false
            }
        }
    };
    HOSTING.store(false, Ordering::Release);
    HOST_THREAD.store(c.life.running(), Ordering::Release);
    gone
}

// --- what an app is told ---------------------------------------------------------------------------------------------------

/// One click, hover or key for an app: which window gets which callback events, and where the pointer is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub hwnd: isize,
    /// The app's process (0: unknown): it is allowed to take the foreground (its menu or its window must be able to).
    pub pid: u32,
    pub callback_msg: u32,
    pub uid: u32,
    pub version: u32,
    /// `WM_*` / `NIN_*` events, in order (`dbb_win::tray::table::click_events`).
    pub events: Vec<u32>,
    /// A screen point of the icon (version 4 sends it in `wParam`; negative on a monitor left of or above the primary).
    pub anchor: (i32, i32),
}

impl Delivery {
    /// `(message, wParam, lParam)` for each event, with the encoding of the icon's version.
    pub fn messages(&self) -> Vec<(u32, usize, isize)> {
        self.events
            .iter()
            .map(|e| {
                let (wp, lp) =
                    callback_params(self.version, *e, self.uid, self.anchor.0, self.anchor.1);
                (self.callback_msg, wp, lp)
            })
            .collect()
    }

    /// The app may be about to open a menu or a window: a click or a key, not a hover (`WM_MOUSEMOVE`, `NIN_POPUPOPEN`,
    /// `NIN_POPUPCLOSE`), which must not hand the foreground to an app that only draws a pop-up.
    pub fn wants_foreground(&self) -> bool {
        self.events
            .iter()
            .any(|e| !matches!(*e, WM_MOUSEMOVE | NIN_POPUPOPEN | NIN_POPUPCLOSE))
    }
}

/// One thing done for an app, in order ([`Delivery::acts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// `AllowSetForegroundWindow(pid)`: the app may take the foreground for its menu (it calls `SetForegroundWindow(own
    /// window)` before `TrackPopupMenu`). A refusal is logged and not widened: [`Act::AllowAny`] is for an unknown process.
    Allow(u32),
    /// `AllowSetForegroundWindow(ASFW_ANY)` for this click only: the app's process is not known (the dock launch does the same).
    AllowAny,
    /// `PostMessage(hwnd, msg, wp, lp)` to the icon's window.
    Post { msg: u32, wp: usize, lp: isize },
}

impl Delivery {
    /// What is done, in order: for a click or a key the grant to take the foreground comes **before** the first post (the app
    /// reads its message on its own thread, so it may ask for the foreground at once), and never for a hover. A caller that
    /// closes our popover must have done it without giving the foreground back first (`popup::pin::should_restore`).
    pub fn acts(&self) -> Vec<Act> {
        let mut acts = Vec::new();
        if self.wants_foreground() {
            acts.push(if self.pid != 0 {
                Act::Allow(self.pid)
            } else {
                Act::AllowAny
            });
        }
        acts.extend(
            self.messages()
                .into_iter()
                .map(|(msg, wp, lp)| Act::Post { msg, wp, lp }),
        );
        acts
    }
}

/// The grant, as one word for the log.
fn allow(pid: u32) -> String {
    // SAFETY: a plain call with a process id; a failure only means the app's menu may open behind other windows. There is
    // no wider grant to fall back on: `ASFW_ANY` would let any process take the foreground, and it is for pid 0 only.
    match unsafe { AllowSetForegroundWindow(pid) } {
        Ok(()) => format!("pid {pid}"),
        Err(e) => format!("pid {pid} refused ({e})"),
    }
}

/// Carries out [`Delivery::acts`]. Returns how many callbacks were posted. A window that is gone is dropped from the model
/// (the chevron follows). A click or a key logs one debug line: the grant and every message posted, with its `wParam` and
/// `lParam` as the app gets them.
pub fn deliver(d: &Delivery) -> usize {
    if d.callback_msg == 0 || d.hwnd == 0 {
        return 0;
    }
    let hwnd = HWND(d.hwnd as *mut _);
    let (mut posted, mut grant, mut sent) = (0, String::from("none"), Vec::new());
    for act in d.acts() {
        match act {
            Act::Allow(pid) => grant = allow(pid),
            Act::AllowAny => {
                // SAFETY: a plain call.
                grant = match unsafe { AllowSetForegroundWindow(ASFW_ANY) } {
                    Ok(()) => "ASFW_ANY (pid unknown)".into(),
                    Err(e) => format!("ASFW_ANY refused ({e})"),
                };
            }
            Act::Post { msg, wp, lp } => {
                // SAFETY: a plain post; a window that is gone, or one of a higher integrity level (UIPI), refuses it.
                let ok = unsafe { PostMessageW(Some(hwnd), msg, WPARAM(wp), LPARAM(lp)) };
                if let Err(e) = &ok {
                    log::debug!("tray callback {msg:#x} to {:#x}: {e}", d.hwnd);
                }
                posted += usize::from(ok.is_ok());
                sent.push(format!(
                    "{}{}",
                    if ok.is_ok() { "" } else { "FAILED " },
                    describe(d.version, wp, lp)
                ));
            }
        }
    }
    if d.wants_foreground() {
        log::debug!(
            "tray click: hwnd {:#x} pid {} v{} uid {} callback {:#x} anchor {:?} grant [{grant}] posted {posted}/{}: {}",
            d.hwnd,
            d.pid,
            d.version,
            d.uid,
            d.callback_msg,
            d.anchor,
            sent.len(),
            sent.join(", ")
        );
    }
    if posted == 0 && !window_alive(d.hwnd) {
        let _ = snapshot();
    }
    posted
}

/// `WM_RBUTTONUP(wp 0x…, lp 0x…)`: one posted message for the log (`version` tells where the event is: `lParam` before
/// version 4, its low word from version 4).
fn describe(version: u32, wp: usize, lp: isize) -> String {
    let event = if version >= 4 {
        (lp as u32) & 0xFFFF
    } else {
        lp as u32
    };
    format!("{}(wp {wp:#x}, lp {lp:#x})", event_name(event))
}

#[cfg(test)]
mod tests;
