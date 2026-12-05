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

pub mod host;
mod icons;
pub mod model;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use dbb_win::tray::{payload::Packet, table::callback_params};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, IsWindow, PostMessageW};

pub use model::IconView;
use model::{Applied, Image, Model};

static MODEL: LazyLock<Mutex<Model>> = LazyLock::new(|| Mutex::new(Model::default()));
static HOST: Mutex<Backend> = Mutex::new(Backend { running: None, closing: None });
/// The host's window exists (what [`hosting`] answers without a lock).
static HOSTING: AtomicBool = AtomicBool::new(false);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

// --- the model, for the host's thread ------------------------------------------------------------------------------------

pub(crate) fn apply(p: &Packet, image: Option<Arc<Image>>, pid: u32) -> Applied {
    lock(&MODEL).apply(p, image, pid)
}

/// The process `pid` ended. `true` when the visible list changed.
pub(crate) fn remove_pid(pid: u32) -> bool {
    lock(&MODEL).remove_pid(pid)
}

/// The host ended: no icon is held any more. The UI is told (the chevron goes).
pub(crate) fn clear_model() {
    lock(&MODEL).clear();
    crate::msgs::post_tray();
}

// --- the model, for the UI thread ---------------------------------------------------------------------------------------

/// How many icons are visible now (no window is asked: the bar item uses it on every draw).
pub fn visible_count() -> usize {
    lock(&MODEL).visible_count()
}

/// The visible icons, in the order apps added them, after the ones whose window is gone were removed (`IsWindow`).
pub fn snapshot() -> Vec<IconView> {
    let mut m = lock(&MODEL);
    // SAFETY: `IsWindow` accepts any handle value.
    if m.prune(|h| unsafe { IsWindow(Some(HWND(h as *mut _))) }.as_bool()) {
        crate::msgs::post_tray();
    }
    m.views()
}

/// The host's window exists.
pub fn hosting() -> bool {
    HOSTING.load(Ordering::Acquire)
}

// --- the lifecycle ---------------------------------------------------------------------------------------------------------

/// What starts and stops the host: the real one is a thread ([`Backend`]), a test gives a recording one.
pub trait Host {
    /// Makes the window and tells the apps. `Err`: nothing exists.
    fn start(&mut self, skip: &[u32]) -> Result<(), String>;
    /// Destroys the window and tells the apps to go back to explorer. `wait`: until it is done (the process is ending).
    fn stop(&mut self, wait: bool);
}

/// `top_bar.tray` as the lifecycle sees it: a host is wanted, and one is running.
#[derive(Debug, Default)]
pub struct Lifecycle {
    on: bool,
}

impl Lifecycle {
    #[cfg(test)]
    pub fn on(&self) -> bool {
        self.on
    }

    /// Makes the host match `want`: starts it when it should run and does not, stops it (without waiting) when it runs and
    /// should not, does nothing otherwise. A host that cannot start leaves the lifecycle off, and says why.
    pub fn sync(&mut self, want: bool, skip: &[u32], host: &mut impl Host) -> Result<(), String> {
        match (want, self.on) {
            (true, false) => {
                host.start(skip)?;
                self.on = true;
            }
            (false, true) => {
                host.stop(false);
                self.on = false;
            }
            _ => {}
        }
        Ok(())
    }

    /// The process is ending: a host that runs is stopped and waited for (bounded), so the apps hear `TaskbarCreated` before
    /// the process is gone.
    pub fn shutdown(&mut self, host: &mut impl Host) {
        if std::mem::take(&mut self.on) {
            host.stop(true);
        }
    }
}

static LIFECYCLE: Mutex<Lifecycle> = Mutex::new(Lifecycle { on: false });

/// The real host: a thread with a window, and the thread of one that was asked to close.
struct Backend {
    running: Option<host::HostHandle>,
    /// A host that was asked to close without waiting: the next start waits for it (a class cannot be registered twice).
    closing: Option<host::HostHandle>,
}

impl Host for Backend {
    fn start(&mut self, skip: &[u32]) -> Result<(), String> {
        if let Some(mut old) = self.closing.take() {
            if !old.wait(host::STOP_WAIT) {
                self.closing = Some(old);
                return Err("the previous tray host is still closing".into());
            }
        }
        let handle = host::spawn(host::Options { skip_pids: skip.to_vec(), isolated_class: None })?;
        self.running = Some(handle);
        HOSTING.store(true, Ordering::Release);
        Ok(())
    }

    fn stop(&mut self, wait: bool) {
        HOSTING.store(false, Ordering::Release);
        let Some(mut h) = self.running.take() else { return };
        h.close();
        if wait {
            if !h.wait(host::STOP_WAIT) {
                log::warn!("tray host: its thread did not end in {:?}; the guard tells the apps if this process dies", host::STOP_WAIT);
            }
        } else {
            self.closing = Some(h);
        }
    }
}

/// Starts or stops the host to match `top_bar.tray` (`want`). `skip_pids`: processes the `TaskbarCreated` broadcast leaves
/// out besides this one (the guard). Called from the UI thread; the thread start waits for the window (a registration and
/// a window: milliseconds), the stop does not wait.
pub fn sync(want: bool, skip_pids: &[u32]) {
    let mut life = lock(&LIFECYCLE);
    let mut backend = lock(&HOST);
    if let Err(e) = life.sync(want, skip_pids, &mut *backend) {
        log::warn!("tray host: {e}");
        HOSTING.store(false, Ordering::Release);
    }
    if !want {
        // The icons are gone from the UI now, whatever the thread is still doing.
        lock(&MODEL).clear();
    }
}

/// The UI ends: a running host is stopped, and its thread waited for (at most [`host::STOP_WAIT`]).
pub fn shutdown() {
    let mut life = lock(&LIFECYCLE);
    let mut backend = lock(&HOST);
    life.shutdown(&mut *backend);
    // A host that was asked to close earlier gets the same wait.
    if let Some(mut h) = backend.closing.take() {
        let _ = h.wait(host::STOP_WAIT);
    }
    HOSTING.store(false, Ordering::Release);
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
                let (wp, lp) = callback_params(self.version, *e, self.uid, self.anchor.0, self.anchor.1);
                (self.callback_msg, wp, lp)
            })
            .collect()
    }
}

/// Posts the callbacks to the app, after letting its process take the foreground. Returns how many were posted. A window
/// that is gone is dropped from the model (the chevron follows).
pub fn deliver(d: &Delivery) -> usize {
    if d.callback_msg == 0 || d.hwnd == 0 {
        return 0;
    }
    if d.pid != 0 {
        // SAFETY: a plain call with a process id; a failure only means the app's menu may open behind other windows.
        if let Err(e) = unsafe { AllowSetForegroundWindow(d.pid) } {
            log::debug!("AllowSetForegroundWindow({}): {e}", d.pid);
        }
    }
    let hwnd = HWND(d.hwnd as *mut _);
    let mut posted = 0;
    for (msg, wp, lp) in d.messages() {
        // SAFETY: a plain post; a window that is gone, or one of a higher integrity level (UIPI), refuses it.
        match unsafe { PostMessageW(Some(hwnd), msg, WPARAM(wp), LPARAM(lp)) } {
            Ok(()) => posted += 1,
            Err(e) => log::debug!("tray callback {msg:#x} to {:#x}: {e}", d.hwnd),
        }
    }
    if posted == 0 {
        // SAFETY: `IsWindow` accepts any handle value.
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            let _ = snapshot();
        }
    }
    posted
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbb_win::tray::table::{Button, NIN_SELECT, WM_CONTEXTMENU, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP};

    #[derive(Default)]
    struct Recording {
        calls: Vec<String>,
        fail_start: bool,
    }

    impl Host for Recording {
        fn start(&mut self, skip: &[u32]) -> Result<(), String> {
            if self.fail_start {
                self.calls.push("start failed".into());
                return Err("no window".into());
            }
            // The real host makes the window, then posts TaskbarCreated (`host::run_steps`).
            self.calls.push(format!("start skip={skip:?}"));
            Ok(())
        }

        fn stop(&mut self, wait: bool) {
            // The real host destroys the window, then posts TaskbarCreated again.
            self.calls.push(format!("stop wait={wait}"));
        }
    }

    #[test]
    fn turning_the_setting_on_starts_the_host_once_and_off_stops_it_once() {
        let (mut life, mut host) = (Lifecycle::default(), Recording::default());
        life.sync(false, &[], &mut host).unwrap();
        assert!(host.calls.is_empty() && !life.on(), "off stays off: no window, no broadcast");
        life.sync(true, &[77], &mut host).unwrap();
        life.sync(true, &[77], &mut host).unwrap();
        assert_eq!(host.calls, ["start skip=[77]"], "on twice is one start");
        assert!(life.on());
        life.sync(false, &[], &mut host).unwrap();
        life.sync(false, &[], &mut host).unwrap();
        assert_eq!(host.calls, ["start skip=[77]", "stop wait=false"], "the settings app is not made to wait for the thread");
        assert!(!life.on());
        life.sync(true, &[], &mut host).unwrap();
        assert_eq!(host.calls.len(), 3, "on again: a new start (a new broadcast)");
    }

    #[test]
    fn a_host_that_cannot_start_leaves_the_lifecycle_off_and_a_later_try_may_work() {
        let (mut life, mut host) = (Lifecycle::default(), Recording { fail_start: true, ..Recording::default() });
        assert_eq!(life.sync(true, &[], &mut host), Err("no window".into()));
        assert!(!life.on());
        life.sync(false, &[], &mut host).unwrap();
        assert_eq!(host.calls, ["start failed"], "nothing was started, so nothing is stopped");
        host.fail_start = false;
        life.sync(true, &[], &mut host).unwrap();
        assert!(life.on());
    }

    #[test]
    fn the_end_of_the_process_stops_a_running_host_and_waits_for_it() {
        let (mut life, mut host) = (Lifecycle::default(), Recording::default());
        life.shutdown(&mut host);
        assert!(host.calls.is_empty(), "no host: nothing to wait for");
        life.sync(true, &[], &mut host).unwrap();
        life.shutdown(&mut host);
        life.shutdown(&mut host);
        assert_eq!(host.calls, ["start skip=[]", "stop wait=true"], "once, and the broadcast is done before the process ends");
        assert!(!life.on());
    }

    fn delivery(version: u32, events: Vec<u32>, anchor: (i32, i32)) -> Delivery {
        Delivery { hwnd: 0x1234, pid: 99, callback_msg: 0x0401, uid: 7, version, events, anchor }
    }

    #[test]
    fn a_version_0_to_3_callback_carries_the_id_and_the_event() {
        let d = delivery(0, vec![WM_LBUTTONDOWN, WM_LBUTTONUP], (100, 20));
        assert_eq!(d.messages(), [(0x401, 7, WM_LBUTTONDOWN as isize), (0x401, 7, WM_LBUTTONUP as isize)]);
        let d3 = delivery(3, vec![WM_RBUTTONDOWN, WM_RBUTTONUP], (-5, -5));
        assert_eq!(d3.messages(), [(0x401, 7, WM_RBUTTONDOWN as isize), (0x401, 7, WM_RBUTTONUP as isize)], "the anchor is not sent before version 4");
    }

    #[test]
    fn a_version_4_callback_packs_the_anchor_and_the_id() {
        let d = delivery(4, vec![NIN_SELECT], (1500, 40));
        let (msg, wp, lp) = d.messages()[0];
        assert_eq!(msg, 0x401);
        assert_eq!((wp & 0xFFFF, wp >> 16), (1500, 40), "wParam = the anchor");
        assert_eq!((lp & 0xFFFF, (lp >> 16) & 0xFFFF), (NIN_SELECT as isize, 7), "lParam = the event and the id");
        // A monitor left of and above the primary: negative coordinates, 16-bit two's complement.
        let neg = delivery(4, vec![WM_CONTEXTMENU], (-1920, -30));
        let (_, wp, _) = neg.messages()[0];
        assert_eq!(wp & 0xFFFF, (-1920i16) as u16 as usize);
        assert_eq!(wp >> 16, (-30i16) as u16 as usize);
        assert_eq!(dbb_win::tray::table::click_events(4, Button::Right, false), [WM_CONTEXTMENU]);
    }

    #[test]
    fn a_hover_is_a_mouse_move() {
        let d = delivery(4, vec![WM_MOUSEMOVE], (10, 10));
        assert_eq!(d.messages()[0].2 & 0xFFFF, WM_MOUSEMOVE as isize);
        let old = delivery(0, vec![WM_MOUSEMOVE], (10, 10));
        assert_eq!(old.messages(), [(0x401, 7, WM_MOUSEMOVE as isize)]);
    }

    #[test]
    fn nothing_is_posted_without_a_window_or_a_callback_message() {
        assert_eq!(deliver(&Delivery { hwnd: 0, ..delivery(0, vec![WM_LBUTTONUP], (0, 0)) }), 0);
        assert_eq!(deliver(&Delivery { callback_msg: 0, ..delivery(0, vec![WM_LBUTTONUP], (0, 0)) }), 0, "NIF_MESSAGE was never set");
    }
}
