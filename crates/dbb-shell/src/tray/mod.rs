//! The tray (notification area) host, option T1 of docs/shell-design.md 6.5, behind `top_bar.tray` (off by default).
//!
//! ```text
//! host.rs    the Win32 side: a thread with a Shell_TrayWnd window, forwarding to explorer's, icons, process waits, z-order
//! icons.rs   HICON to RGBA, and the picture cache
//! model.rs   the icons as pure data (table of dbb_win::tray, pictures, processes, the remembered order)
//! order_file.rs  the file of that order (`tray-order.json`): read once, written when a new icon identity came
//! saved.rs   the file of the held icons (`tray-icons.json`): what the host puts back at its start (`host::restore`)
//! deliver.rs what an app is told: the callback messages of a click, hover or key, and their delivery
//! rects.rs   where the bars draw the icons, for `Shell_NotifyIconGetRect` (answered by the host)
//! mod.rs     the API of the UI (sync, snapshot), the lifecycle of the host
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

mod deliver;
pub mod host;
mod icons;
pub mod model;
mod order_file;
pub mod rects;
mod saved;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use dbb_win::tray::payload::Packet;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetShellWindow, GetWindowThreadProcessId, IsWindow,
};

pub use deliver::{deliver, Delivery};
pub use model::IconView;
use model::{Applied, Image, Model};

/// The icons held, starting with the order the last run saved (read once, here).
static MODEL: LazyLock<Mutex<Model>> =
    LazyLock::new(|| Mutex::new(Model::with_order(order_file::load())));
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
    m.set_exe_resolver(exe_of_pid);
    m
}

/// The path of the executable of process `pid` (a process that is gone or cannot be queried: `None`).
fn exe_of_pid(pid: u32) -> Option<String> {
    // SAFETY: a plain call; the handle is closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` and `len` are live locals and `len` is the buffer's size in characters.
    let ok = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .is_ok();
    // SAFETY: opened above and not used again.
    let _ = unsafe { CloseHandle(process) };
    ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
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
    let (applied, dirty, saved) = {
        let mut m = model();
        (
            m.apply(p, image, pid, &host::process_alive),
            m.order_dirty(),
            m.saved_dirty(),
        )
    };
    arm_order_save(dirty);
    arm_snapshot_save(saved);
    applied
}

/// The icon of an adoptable `NIM_MODIFY` that explorer holds, taken as an add (from a window of process `pid`).
pub(crate) fn adopt(p: &Packet, image: Option<Arc<Image>>, pid: u32) -> Applied {
    let (applied, dirty, saved) = {
        let mut m = model();
        (m.adopt(p, image, pid), m.order_dirty(), m.saved_dirty())
    };
    arm_order_save(dirty);
    arm_snapshot_save(saved);
    applied
}

/// A new icon identity came: the order file is written a moment later (one timer of the host's thread, the changes of that
/// moment go in one write).
fn arm_order_save(dirty: bool) {
    if dirty {
        host::arm_order_save();
    }
}

/// What the restore needs of the held icons changed: the icons file is written a moment later (the same kind of timer).
fn arm_snapshot_save(dirty: bool) {
    if dirty {
        host::arm_snapshot_save();
    }
}

/// Writes the remembered order when it changed (the host's timer, and the end of the host). The write is made outside the
/// model's lock.
pub(crate) fn save_order() {
    let text = lock(&MODEL).take_order_text();
    if let Some(text) = text {
        order_file::save(&text);
    }
}

/// Whether process `pid` owns an icon the host holds (the rebroadcast leaves such a process alone).
pub(crate) fn holds_pid(pid: u32) -> bool {
    lock(&MODEL).owns(pid)
}

/// The process `pid` ended. `true` when the visible list changed.
pub(crate) fn remove_pid(pid: u32) -> bool {
    let (changed, saved) = {
        let mut m = model();
        (m.remove_pid(pid), m.saved_dirty())
    };
    arm_snapshot_save(saved);
    changed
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

/// How many icons are visible now and have a window (the host logs it after a broadcast settles; its tests read it).
pub fn visible_count() -> usize {
    model().visible_count(window_alive)
}

/// The visible icons, in the remembered order (new ones last, in the order apps added them), after the ones whose window is gone were removed (`IsWindow`).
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
        host::EV_READY => {
            // Apps that look "the taskbar" up read its rectangle: not 1 x 1 at the origin.
            rects::strip::follow_primary();
            c.life.on_ready(gen)
        }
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

#[cfg(test)]
mod tests;
