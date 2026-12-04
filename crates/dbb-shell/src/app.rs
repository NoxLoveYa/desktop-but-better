//! The UI process: the app window, the message loop with its wait set, and the bars (docs/shell-design.md 3, 4).
//!
//! One thread owns everything. The wait set is `[settings folder handle, guard process handle]` plus the thread's
//! message queue (`MsgWaitForMultipleObjectsEx`): the thread sleeps in the kernel until one of them has something.
//! The only timers are one-shot: the 100 ms quiet period after a burst of app-bar notifications and the 150 ms
//! fullscreen hysteresis.
//!
//! Window procedures and other threads never touch [`App`]: they post a `msgs::WM_APP_*` message (explorer may send
//! us messages while one of our `SHAppBarMessage` calls waits, so a handler cannot be re-entered from a procedure).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use dbb_config::Settings;
use dbb_win::comp::{CompHost, SystemWatch};
use windows::{
    core::{w, BOOL, PCWSTR},
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, LRESULT, WAIT_FAILED, WAIT_OBJECT_0, WPARAM},
        System::{
            Console::SetConsoleCtrlHandler,
            LibraryLoader::GetModuleHandleW,
            Threading::INFINITE,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, KillTimer, MsgWaitForMultipleObjectsEx,
            PeekMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetTimer, MSG, MWMO_INPUTAVAILABLE,
            PM_REMOVE, QS_ALLINPUT, WM_CLOSE, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_QUERYENDSESSION, WM_QUIT,
            WM_SETTINGCHANGE, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
        },
    },
};

use crate::appbar::{self, Placed, ABN_FULLSCREENAPP, ABN_POSCHANGED};
use crate::bar::render;
use crate::bar::window::{BarWindow, Kind};
use crate::bar::Rect;
use crate::dock::placement::{self, Transition};
use crate::fullscreen::{self, FullscreenState, Step, Watchers, RESTORE_DELAY_MS};
use crate::guard::{GuardLink, EXIT_RESTART};
use crate::monitors::{self, MonitorDesc, Policy};
use crate::msgs::{self, *};
use crate::settings_watch::{self, SettingsWatch};
use crate::top_bar;

const CLASS_NAME: PCWSTR = w!("DesktopButBetter.Shell");
/// `SPI_SETWORKAREA`, the `wParam` of the `WM_SETTINGCHANGE` that follows every reservation change.
const SPI_SETWORKAREA: usize = 0x2F;
/// `SPI_SETHIGHCONTRAST`: high contrast was switched; the glass becomes an opaque panel (or back).
const SPI_SETHIGHCONTRAST: usize = 0x43;
/// How long logoff waits for explorer to take our reservations back (3.4).
const END_SESSION_WAIT_MS: u64 = 500;
/// While explorer's tray window is hung nothing can be reserved: one bounded retry per second until it answers.
const HUNG_RETRY_MS: u32 = 1000;

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// The bars registered with explorer, for `WM_ENDSESSION`, which arrives as a sent message while the app may be busy.
static REGISTERED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// How the UI was started (docs/shell-design.md 3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `--guard <hwnd>`: the guard supervises us and hides the Windows taskbar.
    Guard(isize),
    /// `--standalone`: no guard; the taskbar stays and the bars sit next to it.
    Standalone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quit {
    /// The user's "Quit": tell the guard to restore and exit.
    All,
    /// Exit code 3: the guard starts a new UI at once.
    Restart,
    /// The guard is gone; just leave.
    GuardGone,
}

struct App {
    hwnd: HWND,
    host: CompHost,
    guard: Option<GuardLink>,
    settings: Settings,
    watch: Option<SettingsWatch>,
    _system: Option<SystemWatch>,
    /// Theme, transparency and high contrast as the glass sees them (`on_system` reads them again).
    glass_env: render::Env,
    monitors: Vec<MonitorDesc>,
    top_bars: Vec<BarWindow>,
    dock: Option<BarWindow>,
    fullscreen: HashMap<String, FullscreenState>,
    watchers: Watchers,
    exit_code: u32,
}

unsafe extern "system" fn app_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_DISPLAYCHANGE => {
            msgs::post_monitors();
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if wp.0 == SPI_SETWORKAREA {
                arm_relayout(hwnd, RELAYOUT_QUIET_MS);
            } else if wp.0 == SPI_SETHIGHCONTRAST {
                msgs::post_system();
            }
            LRESULT(0)
        }
        WM_APP_APPBAR => {
            match msgs::decode_appbar(wp.0) {
                (ABN_POSCHANGED, _) => arm_relayout(hwnd, RELAYOUT_QUIET_MS),
                (ABN_FULLSCREENAPP, _) => msgs::post_fullscreen(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_MONITORS => with_app(|a| a.on_monitors()),
        WM_APP_FULLSCREEN => with_app(|a| a.on_fullscreen()),
        WM_APP_TASKBAR => with_app(|a| a.on_taskbar_created()),
        WM_APP_SYSTEM => with_app(|a| a.on_system()),
        WM_APP_QUIT | WM_CLOSE => with_app(|a| a.quit(Quit::All)),
        WM_APP_RESTART => with_app(|a| a.quit(Quit::Restart)),
        WM_TIMER if wp.0 == TIMER_RELAYOUT => with_app(|a| a.on_relayout_timer()),
        WM_TIMER if wp.0 == TIMER_FULLSCREEN_RESTORE => with_app(|a| a.on_restore_timer()),
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wp.0 != 0 {
                let bars = REGISTERED.lock().map(|r| r.clone()).unwrap_or_default();
                appbar::remove_all_bounded(bars, END_SESSION_WAIT_MS);
            }
            LRESULT(0)
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            msgs::post_taskbar_created();
            LRESULT(0)
        }
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Runs `f` on the app, if it exists and is not borrowed (a handler that re-entered would be a bug; it is logged and
/// the message dropped, not turned into a panic inside a window procedure).
fn with_app(f: impl FnOnce(&mut App)) -> LRESULT {
    APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut slot) => {
            if let Some(app) = slot.as_mut() {
                f(app);
            }
        }
        Err(_) => log::warn!("a handler was re-entered; the message is dropped"),
    });
    LRESULT(0)
}

fn arm_relayout(hwnd: HWND, ms: u32) {
    // SAFETY: our own window; setting the same timer id again restarts it, which is the coalescing.
    unsafe { SetTimer(Some(hwnd), TIMER_RELAYOUT, ms, None) };
}

unsafe extern "system" fn ctrl_handler(ctrl_type: u32) -> BOOL {
    // CTRL_C_EVENT 0, CTRL_BREAK_EVENT 1, CTRL_CLOSE_EVENT 2.
    if ctrl_type > 2 || msgs::app_hwnd() == 0 {
        return false.into();
    }
    log::info!("console control event {ctrl_type}: quitting");
    msgs::post_quit();
    true.into()
}

fn create_app_window() -> Result<HWND, String> {
    // SAFETY: plain calls with literals; the procedure is `extern "system"`.
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(app_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 {
            return Err("RegisterClassExW(app window) failed".into());
        }
        // A hidden top-level window (not message-only: broadcasts such as `TaskbarCreated` do not reach those).
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS_NAME,
            w!("desktop-but-better shell"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW(app window): {e}"))
    }
}

impl App {
    fn start_bars(&mut self) {
        self.monitors = monitors::enumerate();
        log::info!(
            "monitors: {}",
            self.monitors
                .iter()
                .map(|m| format!("{} {}x{}@{} dpi {}{}", m.device, m.rect.width(), m.rect.height(), m.rect.left, m.dpi, if m.primary { " primary" } else { "" }))
                .collect::<Vec<_>>()
                .join("; ")
        );
        self.reconcile();
        self.restart_watchers();
        self.on_fullscreen();
    }

    fn policy(&self) -> Policy {
        Policy {
            top_bar_enabled: self.settings.top_bar.enabled,
            monitors: self.settings.monitors,
            dock_enabled: self.settings.dock.enabled,
            dock_monitor: self.settings.dock.monitor,
        }
    }

    fn monitor(&self, device: &str) -> Option<&MonitorDesc> {
        self.monitors.iter().find(|m| m.device == device)
    }

    /// Creates, moves and destroys bars until they are the ones the settings and the monitors ask for, then lays
    /// everything out.
    fn reconcile(&mut self) {
        let wanted = monitors::wanted(&self.monitors, &self.policy(), self.dock.as_ref().map(|d| d.device.as_str()));

        let (keep, gone): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.top_bars).into_iter().partition(|b| wanted.top_bars.contains(&b.device));
        self.top_bars = keep;
        for bar in gone {
            self.retire(bar);
        }
        for device in &wanted.top_bars {
            if !self.top_bars.iter().any(|b| &b.device == device) {
                if let Some(bar) = self.create_bar(Kind::TopBar, device) {
                    self.top_bars.push(bar);
                }
            }
        }

        match (&wanted.dock, self.dock.take()) {
            (None, Some(old)) => self.retire(old),
            (Some(device), None) => self.dock = self.create_bar(Kind::Dock, device),
            (Some(device), Some(mut dock)) => {
                if &dock.device != device {
                    if let Some(m) = self.monitors.iter().find(|m| &m.device == device) {
                        log::info!("dock moves from {} to {}", dock.device, device);
                        placement::move_to(&mut dock, m, &self.settings.dock, Transition::Instant);
                    }
                }
                self.dock = Some(dock);
            }
            (None, None) => {}
        }
        self.layout_all();
    }

    fn create_bar(&mut self, kind: Kind, device: &str) -> Option<BarWindow> {
        let m = self.monitor(device)?;
        let corner = Rect { left: m.rect.left, top: m.rect.top, right: m.rect.left + 1, bottom: m.rect.top + 1 };
        match BarWindow::create(kind, device, &self.host, corner) {
            Ok(mut bar) => {
                bar.set_look(self.look());
                Some(bar)
            }
            Err(e) => {
                log::error!("cannot create the {kind:?} on {device}: {e}");
                None
            }
        }
    }

    /// Tells the guard, takes the reservation back and destroys the pair.
    fn retire(&mut self, bar: BarWindow) {
        if bar.announced {
            if let Some(g) = &self.guard {
                g.bar_removed(bar.hwnd());
            }
        }
        drop(bar); // ABM_REMOVE, then the glass tree, then the windows
        self.publish_registered();
    }

    /// Reserves and places every bar. Cheap when nothing changed: one `QUERYPOS` per bar, no `SETPOS`.
    fn layout_all(&mut self) {
        let mut hung = false;
        for bar in &mut self.top_bars {
            if let Some(m) = self.monitors.iter().find(|m| m.device == bar.device) {
                hung |= top_bar::layout(bar, m, &self.settings.top_bar) == Placed::ExplorerHung;
            }
        }
        if let Some(dock) = &mut self.dock {
            if let Some(m) = self.monitors.iter().find(|m| m.device == dock.device) {
                hung |= crate::dock::placement::layout(dock, m, &self.settings.dock) == Placed::ExplorerHung;
            }
        }
        if hung {
            log::warn!("explorer's tray window is hung: reservations wait, retrying in {HUNG_RETRY_MS} ms");
            arm_relayout(self.hwnd, HUNG_RETRY_MS);
        }
        self.sync_guard();
        self.apply_z_order();
    }

    /// `DBB_APPBAR_ADD` for bars that just registered, `DBB_APPBAR_DEL` for bars that stopped reserving.
    fn sync_guard(&mut self) {
        let guard = self.guard.as_ref();
        for bar in self.top_bars.iter_mut().chain(self.dock.iter_mut()) {
            let registered = bar.appbar.is_registered();
            if bar.reserves && registered && !bar.announced {
                if let Some(g) = guard {
                    g.bar_added(bar.hwnd());
                }
                bar.announced = true;
            } else if !bar.reserves && bar.announced {
                if let Some(g) = guard {
                    g.bar_removed(bar.hwnd());
                }
                bar.announced = false;
            }
        }
        self.publish_registered();
    }

    fn publish_registered(&self) {
        if let Ok(mut list) = REGISTERED.lock() {
            *list = self
                .top_bars
                .iter()
                .chain(self.dock.iter())
                .filter(|b| b.appbar.is_registered())
                .map(BarWindow::hwnd)
                .collect();
        }
    }

    fn our_windows(&self) -> Vec<isize> {
        self.top_bars.iter().chain(self.dock.iter()).flat_map(BarWindow::hwnds).collect()
    }

    fn restart_watchers(&mut self) {
        let ours = self.our_windows();
        self.watchers.restart(&self.monitors, &ours);
    }

    /// Bars of a monitor with a fullscreen app are out of topmost; all others topmost.
    fn apply_z_order(&mut self) {
        for bar in self.top_bars.iter_mut().chain(self.dock.iter_mut()) {
            let hidden = self.fullscreen.get(&bar.device).is_some_and(FullscreenState::hidden);
            bar.set_topmost(!hidden);
        }
    }

    // --- handlers -----------------------------------------------------------------------------------------------

    fn on_monitors(&mut self) {
        msgs::take_monitors();
        let new = monitors::enumerate();
        let changes = monitors::diff(&self.monitors, &new);
        self.monitors = new;
        if changes.is_empty() {
            return;
        }
        log::info!("monitors changed: {changes:?}");
        let set: Vec<&str> = self.monitors.iter().map(|m| m.device.as_str()).collect();
        self.fullscreen.retain(|d, _| set.contains(&d.as_str()));
        self.reconcile();
        self.restart_watchers();
        self.on_fullscreen();
    }

    fn on_relayout_timer(&mut self) {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_RELAYOUT) };
        self.layout_all();
    }

    /// Explorer restarted: it forgot every app bar. `ABM_NEW` again for all of them, then the same strips.
    fn on_taskbar_created(&mut self) {
        log::info!("TaskbarCreated: registering the bars again");
        for bar in self.top_bars.iter_mut().chain(self.dock.iter_mut()) {
            bar.appbar.forget();
        }
        self.layout_all();
    }

    fn on_fullscreen(&mut self) {
        msgs::take_fullscreen();
        let ours = self.our_windows();
        let mut start_timer = false;
        for m in &self.monitors {
            let now = fullscreen::is_fullscreen_now(m, &ours);
            let state = self.fullscreen.entry(m.device.clone()).or_default();
            match state.observe(now) {
                Step::Hide => log::info!("fullscreen app on {}: bars drop out of topmost", m.device),
                Step::StartRestore => start_timer = true,
                _ => {}
            }
        }
        if start_timer {
            // SAFETY: our own window and timer id.
            unsafe { SetTimer(Some(self.hwnd), TIMER_FULLSCREEN_RESTORE, RESTORE_DELAY_MS, None) };
        }
        self.apply_z_order();
    }

    fn on_restore_timer(&mut self) {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FULLSCREEN_RESTORE) };
        let ours = self.our_windows();
        for m in &self.monitors {
            let now = fullscreen::is_fullscreen_now(m, &ours);
            if let Some(state) = self.fullscreen.get_mut(&m.device) {
                if state.restore_due(now) == Step::Restore {
                    log::info!("fullscreen app left {}: bars topmost again", m.device);
                }
            }
        }
        self.apply_z_order();
    }

    /// The look of the bars now: `glass.*` from the settings, the theme, transparency and high contrast from Windows.
    fn look(&self) -> crate::glass_window::Look {
        render::look(&self.settings.glass, &self.glass_env)
    }

    /// A system setting changed (transparency, theme, high contrast, animations) or the GPU device was lost: every bar
    /// takes the new look and draws again, and a GPU side that failed or was lost is built again.
    fn on_system(&mut self) {
        self.glass_env = render::Env::read(self._system.as_ref().map(SystemWatch::snapshot));
        log::debug!("system settings: {:?}; device lost: {}", self.glass_env, crate::glass_window::device_lost());
        let look = self.look();
        for bar in self.top_bars.iter_mut().chain(self.dock.iter_mut()) {
            bar.apply_system(look);
        }
    }

    /// The settings folder changed: re-read the file and apply the difference (7.1).
    fn on_settings_signal(&mut self) {
        let Some(watch) = &self.watch else { return };
        let keys = watch.on_signal(&mut self.settings);
        self.apply_settings(&keys);
    }

    fn apply_settings(&mut self, keys: &[String]) {
        let plan = settings_watch::plan(keys);
        if plan.bars {
            self.reconcile();
            self.restart_watchers();
            self.on_fullscreen();
        } else if plan.layout {
            self.layout_all();
        }
        if plan.look {
            let look = self.look();
            for bar in self.top_bars.iter_mut().chain(self.dock.iter_mut()) {
                bar.set_look(look);
            }
        }
    }

    fn quit(&mut self, how: Quit) {
        match how {
            Quit::All => {
                if let Some(g) = &self.guard {
                    g.quit_all();
                }
            }
            Quit::Restart => self.exit_code = EXIT_RESTART,
            Quit::GuardGone => log::warn!("the guard exited; the UI leaves"),
        }
        // SAFETY: a plain call; ends the message loop of this thread.
        unsafe { PostQuitMessage(0) };
    }

    /// Everything that must end before the process does: watchers, bars (each takes its reservation back), windows.
    fn shutdown(&mut self) {
        self.watchers.stop();
        for bar in std::mem::take(&mut self.top_bars) {
            self.retire(bar);
        }
        if let Some(dock) = self.dock.take() {
            self.retire(dock);
        }
        crate::glass_window::release();
        self.watch = None;
        self._system = None;
    }
}

enum Wake {
    Settings,
    Guard,
    Messages,
}

/// The handles of this turn of the loop, in wait order.
fn wait_set() -> Vec<(Wake, HANDLE)> {
    APP.with(|cell| {
        let mut set = Vec::new();
        if let Ok(slot) = cell.try_borrow() {
            if let Some(app) = slot.as_ref() {
                if let Some(w) = &app.watch {
                    set.push((Wake::Settings, w.handle()));
                }
                if let Some(h) = app.guard.as_ref().and_then(GuardLink::process) {
                    set.push((Wake::Guard, h));
                }
            }
        }
        set
    })
}

/// Drains the queue. `true` once `WM_QUIT` was taken.
fn pump() -> bool {
    let mut msg = MSG::default();
    // SAFETY: `msg` outlives the calls; the window procedures are ours.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return true;
            }
            DispatchMessageW(&msg);
        }
    }
    false
}

fn message_loop() {
    loop {
        let set = wait_set();
        let handles: Vec<HANDLE> = set.iter().map(|(_, h)| *h).collect();
        let list = (!handles.is_empty()).then_some(&handles[..]);
        // SAFETY: `handles` outlives the call; `MWMO_INPUTAVAILABLE` returns for input that was already queued.
        let r = unsafe { MsgWaitForMultipleObjectsEx(list, INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        if r == WAIT_FAILED {
            log::error!("MsgWaitForMultipleObjectsEx failed: {}", windows::core::Error::from_thread());
            return;
        }
        let wake = match r.0.checked_sub(WAIT_OBJECT_0.0).map(|i| i as usize) {
            Some(i) if i < set.len() => &set[i].0,
            _ => &Wake::Messages,
        };
        match wake {
            Wake::Messages => {
                if pump() {
                    return;
                }
            }
            Wake::Settings => {
                with_app(|a| a.on_settings_signal());
            }
            Wake::Guard => {
                // A `DBB_QUIT_ALL` we posted ourselves is already on its way; the guard handle only matters when it
                // died on its own.
                with_app(|a| a.quit(Quit::GuardGone));
                if pump() {
                    return;
                }
            }
        }
    }
}

/// Runs the UI until it quits. Returns the process exit code: 0, or 3 for "restart".
pub fn run(mode: Mode) -> Result<u32, String> {
    let hwnd = create_app_window()?;
    // SAFETY: a plain call with a literal.
    TASKBAR_CREATED.store(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }, Ordering::Relaxed);
    msgs::set_app_hwnd(hwnd.0 as isize);

    let host = match CompHost::new() {
        Ok(h) => h,
        Err(e) => {
            msgs::set_app_hwnd(0);
            // SAFETY: our window, destroyed once.
            let _ = unsafe { DestroyWindow(hwnd) };
            return Err(format!("composition host: {e}"));
        }
    };
    let guard = match mode {
        Mode::Guard(h) => Some(GuardLink::connect(h)),
        Mode::Standalone => {
            // SAFETY: the handler is an `extern "system"` function that never unwinds.
            if let Err(e) = unsafe { SetConsoleCtrlHandler(Some(ctrl_handler), true) } {
                log::warn!("SetConsoleCtrlHandler: {e}");
            }
            None
        }
    };
    let system = match SystemWatch::new(|_| msgs::post_system()) {
        Ok(s) => Some(s),
        Err(e) => {
            log::warn!("UISettings watch: {e}");
            None
        }
    };
    let app = App {
        hwnd,
        host,
        guard,
        settings: settings_watch::load_initial(),
        watch: SettingsWatch::new(),
        glass_env: render::Env::read(system.as_ref().map(SystemWatch::snapshot)),
        _system: system,
        monitors: Vec::new(),
        top_bars: Vec::new(),
        dock: None,
        fullscreen: HashMap::new(),
        watchers: Watchers::default(),
        exit_code: 0,
    };
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    with_app(|a| a.start_bars());

    message_loop();

    let code = APP.with(|cell| {
        let mut slot = cell.borrow_mut();
        let mut app = slot.take();
        let code = app.as_ref().map_or(0, |a| a.exit_code);
        if let Some(a) = app.as_mut() {
            a.shutdown();
        }
        code
    });
    msgs::set_app_hwnd(0);
    // SAFETY: our window, destroyed once, after the bars are gone.
    let _ = unsafe { DestroyWindow(hwnd) };
    Ok(code)
}
