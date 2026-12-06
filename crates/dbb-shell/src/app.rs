//! The UI process: the app window, the message loop with its wait set, and the bars (docs/shell-design.md 3, 4).
//!
//! One thread owns everything. The wait set is `[settings folder handle, guard process handle]` plus the thread's
//! message queue (`MsgWaitForMultipleObjectsEx`): the thread sleeps in the kernel until one of them has something.
//! The only timers are one-shot: the 100 ms quiet period after a burst of app-bar notifications and the fullscreen
//! hysteresis (`fullscreen::RESTORE_DELAY_MS`).
//!
//! Window procedures and other threads never touch [`App`]: they post a `msgs::WM_APP_*` message (explorer may send
//! us messages while one of our `SHAppBarMessage` calls waits, so a handler cannot be re-entered from a procedure).
//!
//! Handlers still go through [`Serial`]: a blocking call inside one (COM, a sent message) can dispatch our window
//! procedure again, and the message then waits and runs when the handler returns, in order. It is never dropped.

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
            Console::SetConsoleCtrlHandler, LibraryLoader::GetModuleHandleW, Threading::INFINITE,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, KillTimer,
            MsgWaitForMultipleObjectsEx, PeekMessageW, PostQuitMessage, RegisterClassExW,
            RegisterWindowMessageW, SetTimer, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT,
            WM_CLOSE, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_HOTKEY, WM_MOUSEMOVE, WM_QUERYENDSESSION,
            WM_QUIT, WM_SETTINGCHANGE, WM_TIMECHANGE, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_POPUP,
        },
    },
};

use crate::appbar::{
    self, RelayoutBackoff, RelayoutStep, Stall, ABN_FULLSCREENAPP, ABN_POSCHANGED,
};
use crate::apps::{Delta as AppsDelta, Tracker};
use crate::backdrop_timer::OneShot;
use crate::bar::render;
use crate::bar::window::{BarWindow, Kind};
use crate::bar::Rect;
use crate::dock::dodge;
use crate::dock::follow::{self, Follow};
use crate::dock::placement;
use crate::dock::{wm as dock_wm, DockUi};
use crate::fullscreen::{self, FullscreenState, Step, Watchers, RESTORE_DELAY_MS};
use crate::guard::{GuardLink, EXIT_RESTART};
use crate::refraction_triggers::{self, Triggers};

/// The UI's exit code for "I cannot start": the guard counts a crash (`supervise::Supervisor`).
const EXIT_FATAL: u32 = 1;
use crate::monitors::{self, MonitorDesc, Policy};
use crate::msgs::{self, *};
use crate::reentry::{Serial, Tag};
use crate::settings_watch::{self, SettingsWatch};
use crate::top_bar;

const CLASS_NAME: PCWSTR = w!("DesktopButBetter.Shell");
/// `SPI_SETWORKAREA`, the `wParam` of the `WM_SETTINGCHANGE` that follows every reservation change.
const SPI_SETWORKAREA: usize = 0x2F;
/// `SPI_SETHIGHCONTRAST`: high contrast was switched; the glass becomes an opaque panel (or back).
const SPI_SETHIGHCONTRAST: usize = 0x43;
/// `SPI_SETDESKWALLPAPER`: the wallpaper changed (also sent for each step of a slideshow).
const SPI_SETDESKWALLPAPER: usize = 0x14;
/// How long logoff waits for explorer to take our reservations back (3.4).
const END_SESSION_WAIT_MS: u64 = 500;

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// The bars registered with explorer, for `WM_ENDSESSION`, which arrives as a sent message while the app may be busy.
static REGISTERED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

thread_local! {
    static APP: Serial<App> = const { Serial::new() };
}

/// How the UI was started (docs/shell-design.md 3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `--guard <hwnd>`: the guard supervises us and hides the Windows taskbar.
    Guard(isize),
    /// `--standalone`: no guard; the taskbar stays and the bars sit next to it.
    Standalone,
}

/// Development options of `--standalone` runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DevOpts {
    /// `--only-monitor`: bars and dock only on this monitor.
    pub only_monitor: Option<monitors::Only>,
    /// `--run-secs`: quit after this many seconds.
    pub run_secs: Option<u32>,
    /// `--sim-cursor`: the monitor the cursor is on at given seconds, instead of the real cursor (desktop checks of
    /// the dock's follow mode without moving the mouse).
    pub sim_cursor: Vec<(u32, monitors::Only)>,
    /// `--show-label`: every dock shows the name label of this item without a hover (desktop checks of the label).
    pub show_label: Option<usize>,
    /// `--open-popover`: a popover opens under the first top bar once the bars are up (desktop checks).
    pub open_popover: Option<DevPopover>,
    /// `--pin-popover` (repeatable, standalone and guard): these popovers open pinned once the bars are up, so they stay
    /// on screen for debugging.
    pub pin_popovers: Vec<DevPopover>,
}

/// The popovers `--open-popover` and `--pin-popover` can open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevPopover {
    Calendar,
    About,
    Volume,
    Network,
    Battery,
    Tray,
}

impl DevPopover {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "calendar" => Some(Self::Calendar),
            "about" => Some(Self::About),
            "volume" => Some(Self::Volume),
            "network" => Some(Self::Network),
            "battery" => Some(Self::Battery),
            "tray" => Some(Self::Tray),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quit {
    /// The user's "Quit": tell the guard to restore and exit.
    All,
    /// Exit code 3: the guard starts a new UI at once.
    Restart,
    /// The guard is gone; just leave.
    GuardGone,
    /// The UI cannot start (the GPU warm-up is stuck): leave with exit code 1, the guard counts a crash, starts a new UI
    /// or gives up and restores the taskbar.
    Fatal,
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
    /// The energy-saver value of the last power notification; `None` before one (the status is asked then).
    energy_saver: Option<bool>,
    monitors: Vec<MonitorDesc>,
    top_bars: Vec<BarWindow>,
    /// What the top bars show and do (W7b): front app, clock, hover, clicks.
    top: top_bar::TopBars,
    /// One dock (`dock.monitor` = primary or follow) or one per monitor (`all`).
    docks: Vec<BarWindow>,
    /// The window tracker (shell hook + WinEvents): the model of running apps for the dock and, later, the top bar.
    apps: Option<Tracker>,
    /// The docks' content: items and icons (shared), and per dock the animations and input.
    dock_ui: DockUi,
    fullscreen: HashMap<String, FullscreenState>,
    watchers: Watchers,
    /// The dock follows the cursor to another monitor (W13).
    follow: Follow,
    exit_code: u32,
    only_monitor: Option<monitors::Only>,
    /// The deadline of the refraction windows (60 fps cap, first-frame wait, scheme fade): armed only while one waits.
    backdrop_timer: Option<OneShot>,
    /// Energy saver and session notifications (refraction retries), and the battery notifications while the item is on.
    triggers: Option<Triggers>,
    /// The first layout, one bar per message (`on_boot`); `None` once it is done.
    boot: Option<Boot>,
    /// `--open-popover`: opens when the first layout is done.
    boot_popover: Option<DevPopover>,
    /// `--pin-popover`: open pinned when the first layout is done.
    boot_pins: Vec<DevPopover>,
    /// The first warm-up deadline (`WARM_SLOW_MS`) passed with the GPU still not ready.
    warm_slow_seen: bool,
    /// Whether the guard was told that a bar is visible (`DBB_UI_READY`, once).
    ready: ReadyGate,
    /// The dock (its window) whose scheme the open menu or popover follows: the one on the monitor of its anchor, set
    /// when it opened. `None`: that monitor has no dock.
    popup_dock: Option<isize>,
    /// How far the retry of a layout that explorer did not answer has got (`finish_layout`).
    relayout: RelayoutBackoff,
}

/// The device of the monitor that holds the screen point (`x`, `y`) (an anchor's point), if any does.
fn monitor_at(monitors: &[MonitorDesc], x: i32, y: i32) -> Option<&str> {
    monitors
        .iter()
        .find(|m| x >= m.rect.left && x < m.rect.right && y >= m.rect.top && y < m.rect.bottom)
        .map(|m| m.device.as_str())
}

/// When the guard may hide the Windows taskbar, and that it is told once.
#[derive(Default)]
struct ReadyGate {
    sent: bool,
}

impl ReadyGate {
    /// `true` once: the first layout is over (`booting` false) and at least one bar is on the screen (`shown`), or no bar
    /// is wanted at all (`nothing_to_show`: both disabled by the settings). Bars wanted but none made or shown (every
    /// `create_bar` failed, explorer's tray hung) is not ready: the guard keeps the Windows taskbar, and its 90 s timeout
    /// restarts the UI or gives up and restores.
    fn poll(&mut self, booting: bool, nothing_to_show: bool, shown: usize) -> bool {
        if self.sent || booting || !(nothing_to_show || shown > 0) {
            return false;
        }
        self.sent = true;
        true
    }
}

/// Where the first layout of the bars stands.
struct Boot {
    /// The next bar: the top bars first, then the docks.
    next: usize,
    /// Explorer's tray window was hung for one of them.
    hung: bool,
}

unsafe extern "system" fn app_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_TIMER {
        crate::trace::count("timer", wp.0 as u32);
    } else {
        crate::trace::count("msg", msg);
    }
    let tag = Tag(msg, if msg == WM_TIMER { wp.0 } else { 0 });
    match msg {
        WM_DISPLAYCHANGE => {
            msgs::post_monitors();
            crate::glass_window::display_changed();
            // The layer under the strips may look different now (resolution, arrangement): read it again.
            post_wallpaper_changed();
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if wp.0 == SPI_SETWORKAREA {
                arm_relayout(hwnd, RELAYOUT_QUIET_MS);
            } else if wp.0 == SPI_SETHIGHCONTRAST {
                msgs::post_system();
            } else if wp.0 == SPI_SETDESKWALLPAPER {
                // Another picture (or slideshow step): the top bars read what is under their strips again.
                post_wallpaper_changed();
            } else if is_intl_change(lp) {
                // The user's date and time formats changed: the clock text is made again.
                post_clock();
            }
            LRESULT(0)
        }
        // The system time or time zone changed (sent, so only a post is safe here).
        WM_TIMECHANGE => {
            post_clock();
            crate::popover::post_time_changed();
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
        WM_APP_WAKE => wake_app(),
        WM_APP_MONITORS => with_app(tag, |a| a.on_monitors()),
        WM_APP_FULLSCREEN => with_app(tag, |a| a.on_fullscreen()),
        msgs::WM_APP_FOREGROUND => with_app(tag, |a| a.on_foreground()),
        WM_APP_TASKBAR => with_app(tag, |a| a.on_taskbar_created()),
        msgs::WM_APP_EXPLORER_ANSWERED => {
            let generation = wp.0 as u64;
            with_app(tag, move |a| a.on_explorer_answered(generation))
        }
        WM_APP_SYSTEM => with_app(tag, |a| a.on_system()),
        // A refraction source has a frame, or its capture closed.
        WM_APP_BACKDROP => with_app(tag, |a| a.on_backdrop()),
        WM_APP_RETRY_REFRACTION => with_app(tag, |a| a.retry_refraction()),
        // The volume, mute or output devices changed (`dbb_win::audio`'s worker).
        msgs::WM_APP_AUDIO => with_app(tag, |a| a.on_audio()),
        // The connectivity, the connection or the Wi-Fi signal changed (`dbb_win::network`'s worker).
        msgs::WM_APP_NETWORK => with_app(tag, |a| a.on_network()),
        // A tray icon came, went or changed (the tray host's thread posts it).
        msgs::WM_APP_TRAY => with_app(tag, |a| a.on_tray()),
        // The tray host's thread made its window or ended (`wParam` = its generation, `lParam` = which).
        msgs::WM_APP_TRAY_HOST => {
            let (gen, event) = (wp.0 as u64, lp.0 as u32);
            with_app(tag, move |a| a.on_tray_host(gen, event))
        }
        // The effective power mode changed (`dbb_win::power`'s callback).
        msgs::WM_APP_BATTERY => with_app(tag, |a| {
            msgs::take_battery();
            a.on_battery();
        }),
        // Energy saver changed: the glass reads the system again (`Env::read`), and so does the battery item. The battery
        // level and the power source (registered while the item is on) and the power status only move the battery item.
        refraction_triggers::WM_POWERBROADCAST => {
            if wp.0 == refraction_triggers::PBT_POWERSETTINGCHANGE {
                // SAFETY: `lp` is the `lParam` of this very message.
                if let Some(on) = unsafe { refraction_triggers::energy_saver_of(lp.0) } {
                    with_app(tag, move |a| {
                        a.on_energy_saver(on);
                        a.on_battery();
                    });
                // SAFETY: as above.
                } else if unsafe { refraction_triggers::battery_setting_of(lp.0) } {
                    with_app(tag, |a| a.on_battery());
                }
            } else if wp.0 == refraction_triggers::PBT_APMPOWERSTATUSCHANGE {
                with_app(tag, |a| a.on_battery());
            } else if let Some(resumed) = refraction_triggers::sleep_change(wp.0) {
                // The GPU warm-up's deadlines do not count the time asleep; the battery may have drained or been plugged.
                with_app(tag, move |a| {
                    a.on_power_change(resumed);
                    if resumed {
                        a.on_battery();
                    }
                });
            }
            // SAFETY: forwarding the message this procedure was called with (the default result is TRUE).
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        // Unlock, console or remote connect: a refraction source that failed tries again.
        refraction_triggers::WM_WTSSESSION_CHANGE => {
            if refraction_triggers::is_retry_event(wp.0) {
                msgs::post_retry_refraction();
                // An animated wallpaper has moved on while locked, and a capture that failed there is tried again.
                post_wallpaper_changed();
            }
            LRESULT(0)
        }
        // One step of the first layout: when it is slow the log names where the time went (`trace::end_steps`).
        WM_APP_BOOT => with_app(tag, |a| {
            crate::trace::begin_steps();
            a.on_boot();
            crate::trace::step("boot rest");
            crate::trace::end_steps(|| "boot step".to_string());
        }),
        WM_APP_CURSOR => with_app(tag, |a| a.on_cursor_check()),
        WM_TIMER if wp.0 == TIMER_FOLLOW => with_app(tag, |a| a.on_follow_timer()),
        WM_TIMER if wp.0 == TIMER_SIM_CURSOR => with_app(tag, |a| a.on_sim_cursor_timer()),
        WM_TIMER if wp.0 == TIMER_WARM_DEADLINE => with_app(tag, |a| a.on_warm_deadline()),
        WM_APP_QUIT | WM_CLOSE => with_app(tag, |a| a.quit(Quit::All)),
        WM_APP_RESTART => with_app(tag, |a| a.quit(Quit::Restart)),
        WM_APP_REVEAL => {
            let point = msgs::decode_reveal(wp.0, lp.0);
            with_app(tag, move |a| a.reveal_taskbar(point))
        }
        WM_TIMER if wp.0 == TIMER_RELAYOUT => with_app(tag, |a| {
            crate::trace::begin_steps();
            a.on_relayout_timer();
            crate::trace::step("relayout rest");
            crate::trace::end_steps(|| "relayout".to_string());
        }),
        // The work area after the first direct app bar call: reads the OS only, no app state.
        WM_TIMER if wp.0 == msgs::TIMER_WORK_AREA => {
            // SAFETY: our own window and timer id.
            let _ = unsafe { KillTimer(Some(hwnd), msgs::TIMER_WORK_AREA) };
            appbar::check_work_area_reserved();
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_FULLSCREEN_RESTORE => with_app(tag, |a| a.on_restore_timer()),
        WM_TIMER if wp.0 == TIMER_FOREGROUND_SETTLE => {
            with_app(tag, |a| a.on_foreground_settle_timer())
        }
        // A dock menu waited for Start to leave the foreground and the wait ran out: it opens anyway.
        WM_TIMER if wp.0 == TIMER_MENU_START => with_app(tag, |_| crate::dock::menus::on_timer()),
        WM_TIMER if wp.0 == TIMER_RUN_END => with_app(tag, |a| {
            log::info!("--run-secs elapsed: quitting");
            // SAFETY: our own window and timer id.
            let _ = unsafe { KillTimer(Some(a.hwnd), TIMER_RUN_END) };
            a.quit(Quit::All);
        }),
        // The names worker resolved the name of an app that became the front: the bars draw it.
        top_bar::names::WM_APP_NAMES => with_app(tag, |a| {
            if a.top.take_names() {
                a.sync_fronts();
            }
        }),
        // The top bar's clock timer, time and locale changes, Start check (W7b).
        m if top_bar::owns_message(m, wp.0) => {
            let wp = wp.0;
            with_app(tag, move |a| {
                a.top.on_message(m, wp, &mut a.top_bars, &a.settings)
            })
        }
        // Mouse input of the input windows, forwarded by `glass_window::input_proc` (W7b routes the top bars').
        m if m == crate::dock::wm::INPUT => with_app(tag, move |a| a.on_input(wp.0, lp.0)),
        // The dock (W7a): frames, window tracker, icons, launches, the end of a `starting` state, `TaskbarCreated`.
        WM_TIMER if wp.0 == dock_wm::TIMER_STARTING => with_app(tag, move |a| {
            a.dock_message(dock_wm::TIMER, wp, lp);
        }),
        // The leave timer of an auto-hiding dock.
        WM_TIMER if wp.0 == dock_wm::TIMER_AUTOHIDE => with_app(tag, move |a| {
            a.dock_message(dock_wm::AUTOHIDE, wp, lp);
        }),
        m if dock_wm::owns(m) => with_app(tag, move |a| {
            a.dock_message(m, wp, lp);
        }),
        // Esc during a drag of a pinned icon (the hot key exists only then).
        WM_HOTKEY if wp.0 as i32 == dock_wm::HOTKEY_ESC => with_app(tag, |a| {
            a.dock_ui.cancel_drag(&mut a.docks);
            a.sync_follow_after_slide();
        }),
        // The menus (W14): a request from the dock or a bar, and the row the user picked (`menu::WM_APP_MENU`).
        crate::menus::WM_APP_MENU_OPEN => with_app(tag, |a| a.on_menu_open()),
        crate::menu::WM_APP_MENU => with_app(tag, move |a| a.on_menu_pick(wp.0 as u32)),
        // The calendar and About popovers (W12): a request from the clock click or the dbb menu's About row.
        crate::popover::WM_APP_POPOVER_OPEN => with_app(tag, |a| a.on_popover_open()),
        // The system time changed: an open calendar reads today again (the popup host is not part of `App`).
        crate::popover::WM_APP_POPOVER_TIME => with_app(tag, |_| crate::popup::time_changed()),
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

/// Runs `f` on the app: at once, or, when a handler is busy and a call inside it dispatched this message, right after
/// that handler returns (see [`Serial`]). `tag` names the message in the log. Nothing is dropped while the app exists.
fn with_app(tag: Tag, f: impl FnOnce(&mut App) + 'static) -> LRESULT {
    if APP.with(|serial| serial.run(tag, f)) {
        wake_later();
    }
    LRESULT(0)
}

/// [`WM_APP_WAKE`]: the replay of waiting handlers stopped at its budget; this turn runs the next part (the message loop
/// got its turn in between).
fn wake_app() -> LRESULT {
    msgs::take_wake();
    if APP.with(|serial| serial.drain()) {
        wake_later();
    }
    LRESULT(0)
}

/// Waiting handlers remain: post [`WM_APP_WAKE`]. When that fails they run with the next message that arrives.
fn wake_later() {
    if !msgs::post_wake() {
        log::warn!("handlers are waiting and the wake message could not be posted; they run with the next message");
    }
}

fn arm_relayout(hwnd: HWND, ms: u32) {
    // SAFETY: our own window; setting the same timer id again restarts it, which is the coalescing.
    unsafe { SetTimer(Some(hwnd), TIMER_RELAYOUT, ms, None) };
}

/// `WM_SETTINGCHANGE` with `lParam` = "intl": the user changed a regional setting (date and time formats).
fn is_intl_change(lp: LPARAM) -> bool {
    let p = lp.0 as *const u16;
    if p.is_null() {
        return false;
    }
    let mut units: Vec<u16> = Vec::with_capacity(5);
    for i in 0..5 {
        // SAFETY: for `WM_SETTINGCHANGE` a non-null `lParam` is a NUL-terminated string; reading stops at the NUL, so a
        // shorter string is never read past its end.
        let c = unsafe { p.add(i).read() };
        if c == 0 {
            break;
        }
        units.push(c);
    }
    units == "intl".encode_utf16().collect::<Vec<u16>>()
}

/// The clock needs its text and timer made again (posted: the sender may be explorer in the middle of our call).
fn post_clock() {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
        let _ = unsafe {
            windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(HWND(app as *mut _)),
                top_bar::WM_APP_CLOCK,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

/// The top bars read the wallpaper again (posted: the sender may be explorer in the middle of our call).
fn post_wallpaper_changed() {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
        let _ = unsafe {
            windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(HWND(app as *mut _)),
                top_bar::WM_APP_WALLPAPER,
                WPARAM(top_bar::WALLPAPER_CHANGED),
                LPARAM(0),
            )
        };
    }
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
    /// The dock's messages (`dock::wm`), its timer and `TaskbarCreated`. Returns what the window tracker changed:
    /// the top bar follows `front` from here (W7b).
    fn dock_message(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> AppsDelta {
        // The frame clock and the icons are too frequent to time; the others (the window tracker above all) name their
        // steps when the handler is slow (`trace::end_steps`).
        let timed = !matches!(msg, dock_wm::FRAME | dock_wm::ICONS);
        if timed {
            crate::trace::begin_steps();
        }
        let delta = self.dock_ui.on_message(
            &mut self.docks,
            &self.monitors,
            &mut self.apps,
            msg,
            wp.0,
            lp.0,
        );
        crate::trace::step("dock rest");
        self.sync_follow_after_slide();
        crate::trace::step("follow");
        if delta.front {
            self.sync_fronts();
            crate::trace::step("top bars");
        }
        if timed {
            crate::trace::end_steps(|| format!("dock message {msg:#x}"));
        }
        delta
    }

    /// The top bars show the front app of their monitor, from the tracker's model.
    fn sync_fronts(&mut self) {
        if let Some(tracker) = self.apps.take() {
            self.sync_top_fronts(tracker.model());
            self.apps = Some(tracker);
        }
    }

    /// `UISettings.AnimationsEnabled` for the dock's animations.
    fn sync_animations(&mut self) {
        let on = self
            ._system
            .as_ref()
            .is_none_or(|s| s.snapshot().animations);
        self.dock_ui
            .set_animations(&mut self.docks, &self.monitors, on);
        self.sync_follow_after_slide();
    }

    /// A slide that ended before its time (mode change, target gone) left the dock where it stood: follow's home is
    /// read again.
    fn sync_follow_after_slide(&mut self) {
        if self.dock_ui.take_slide_cut() {
            self.update_follow();
        }
        // A slide pauses the dock's refraction source (it would follow a window that moves every frame, and the dock's
        // monitor changes half way); its end makes the source again for the monitor the dock is on.
        if self.dock_ui.take_slide_changed() {
            self.sync_refraction();
        }
    }

    fn start_bars(&mut self) {
        crate::trace::mark("start_bars begins");
        crate::memtrace::snap("before the bars");
        self.apps = match crate::trace::timed("window tracker start", || {
            Tracker::start(self.hwnd.0 as isize, dock_wm::APPS)
        }) {
            Ok(t) => Some(t),
            Err(e) => {
                log::error!("window tracking: {e}; the dock shows pinned apps only");
                None
            }
        };
        self.sync_animations();
        self.monitors = monitors::restrict(monitors::enumerate(), self.only_monitor.as_ref());
        log::info!(
            "monitors: {}",
            self.monitors
                .iter()
                .map(|m| format!(
                    "{} {}x{}@{} dpi {}{}",
                    m.device,
                    m.rect.width(),
                    m.rect.height(),
                    m.rect.left,
                    m.dpi,
                    if m.primary { " primary" } else { "" }
                ))
                .collect::<Vec<_>>()
                .join("; ")
        );
        // The windows are made now; their reservations, content and first frames follow one bar per turn of the loop
        // (`on_boot`), so the message loop keeps turning while explorer answers.
        crate::trace::timed("create the bars", || self.reconcile_bars());
        if crate::glass_window::warming() {
            // SAFETY: our own window and timer id; a one-shot, killed when the warm-up ends (`on_system`) or fires.
            unsafe {
                SetTimer(
                    Some(self.hwnd),
                    TIMER_WARM_DEADLINE,
                    crate::glass_window::WARM_SLOW_MS,
                    None,
                )
            };
        }
        self.boot = Some(Boot {
            next: 0,
            hung: false,
        });
        msgs::post_boot();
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
        self.reconcile_bars();
        self.layout_all();
        // The bars (or their monitors) changed: read the wallpaper under every strip.
        self.top.request_wallpaper();
    }

    /// The first half of [`reconcile`](Self::reconcile): the bars exist as the settings and monitors ask, not yet placed.
    fn reconcile_bars(&mut self) {
        let wanted = monitors::wanted(
            &self.monitors,
            &self.policy(),
            self.docks.first().map(|d| d.device.as_str()),
        );

        let (keep, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.top_bars)
            .into_iter()
            .partition(|b| wanted.top_bars.contains(&b.device));
        // The bars that retire stay listed (registered) until their turn: a `WM_ENDSESSION` inside an `ABM_REMOVE`
        // must find the others too.
        let n = keep.len();
        self.top_bars = keep;
        self.top_bars.extend(gone);
        while self.top_bars.len() > n {
            if let Some(bar) = self.top_bars.pop() {
                self.retire(bar);
            }
        }
        for device in &wanted.top_bars {
            if !self.top_bars.iter().any(|b| &b.device == device) {
                if let Some(bar) = self.create_bar(Kind::TopBar, device) {
                    self.top_bars.push(bar);
                }
            }
        }

        self.reconcile_docks(&wanted.docks);
    }

    /// Docks on the wanted devices. A dock whose monitor is no longer wanted takes over a wanted monitor that has none:
    /// it only moves and stays registered (S1b); otherwise docks are created, and those left over retire
    /// (`ABM_REMOVE`).
    fn reconcile_docks(&mut self, wanted: &[String]) {
        let have: Vec<String> = self.docks.iter().map(|d| d.device.clone()).collect();
        let plan = monitors::plan_docks(&have, wanted);
        let mut old = std::mem::take(&mut self.docks);
        let mut docks: Vec<BarWindow> = Vec::new();
        let take = |old: &mut Vec<BarWindow>, from: &str| {
            old.iter()
                .position(|d| d.device == from)
                .map(|i| old.remove(i))
        };
        let mut dead: Vec<BarWindow> = Vec::new();
        for device in wanted {
            if plan.keep.contains(device) {
                docks.extend(take(&mut old, device));
            } else if let Some((from, _)) = plan.moves.iter().find(|(_, to)| to == device) {
                // The monitor first: without it the dock stays in `old` and retires below.
                let Some(m) = self.monitors.iter().find(|m| &m.device == device) else {
                    continue;
                };
                let Some(mut dock) = take(&mut old, from) else {
                    continue;
                };
                log::info!("dock moves from {from} to {device}");
                let dpi = crate::bar::ui_dpi(m.dpi, self.settings.dock.scale);
                placement::move_to(&mut dock, m, &self.settings.dock, dpi);
                docks.push(dock);
            } else if plan.create.contains(device) {
                log::info!("dock on {device}");
                docks.extend(self.create_bar(Kind::Dock, device));
            }
        }
        for device in &plan.retire {
            dead.extend(take(&mut old, device));
        }
        // What the plan left over (a move that found no monitor) goes too: no bar is dropped without `retire`.
        dead.extend(old);
        // The dead docks stay listed (registered) until their turn (`WM_ENDSESSION` inside an `ABM_*` call).
        let n = docks.len();
        self.docks = docks;
        self.docks.extend(dead);
        while self.docks.len() > n {
            if let Some(gone) = self.docks.pop() {
                log::info!("dock on {} goes away", gone.device);
                self.retire(gone);
            }
        }
    }

    fn create_bar(&mut self, kind: Kind, device: &str) -> Option<BarWindow> {
        let m = self.monitor(device)?;
        let corner = Rect {
            left: m.rect.left,
            top: m.rect.top,
            right: m.rect.left + 1,
            bottom: m.rect.top + 1,
        };
        match crate::trace::timed_with(
            || format!("create {kind:?} on {device}"),
            || BarWindow::create(kind, device, &self.host, corner),
        ) {
            Ok(mut bar) => {
                bar.set_look(self.look_of(kind));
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
        match bar.kind() {
            Kind::TopBar => self.top.forget(&bar.device),
            Kind::Dock => self.dock_ui.forget(bar.hwnd()),
        }
        drop(bar); // ABM_REMOVE, then the glass tree, then the windows
        self.publish_registered();
    }

    /// Reserves and places every bar. Cheap when nothing changed: one `QUERYPOS` per bar, no `SETPOS`.
    ///
    /// Once explorer did not answer one bar (hung, or no answer in time), the other bars that reserve do not call it: they
    /// keep their windows as placed and wait for the retry ([`Stall`]). A dock that does not reserve (`overlay`, `autohide`)
    /// never needs explorer's answer and is laid out and drawn anyway.
    fn layout_all(&mut self) {
        let mut stall = Stall::default();
        for i in 0..self.top_bars.len() {
            stall.run_for(true, || self.layout_top(i));
        }
        self.prepare_docks();
        let dock_reserves = placement::reserves(self.settings.dock.space);
        for i in 0..self.docks.len() {
            stall.run_for(dock_reserves, || self.layout_dock(i));
        }
        self.finish_layout(stall.stalled());
    }

    /// Reserves and places top bar `i`; `true` when explorer's tray window is hung.
    fn layout_top(&mut self, i: usize) -> bool {
        let Some(bar) = self.top_bars.get_mut(i) else {
            return false;
        };
        let Some(m) = self.monitors.iter().find(|m| m.device == bar.device) else {
            return false;
        };
        let what = crate::trace::label(|| format!("top bar layout + draw on {}", bar.device));
        crate::trace::timed(&what, || self.top.layout(bar, m, &self.settings)).wants_retry()
    }

    /// The items and settings are made once; every dock lays itself out from them.
    fn prepare_docks(&mut self) {
        self.dock_ui
            .prepare(&self.settings.dock, self.apps.as_ref().map(Tracker::model));
    }

    /// Reserves and places dock `i`; `true` when explorer's tray window is hung.
    fn layout_dock(&mut self, i: usize) -> bool {
        let Some(dock) = self.docks.get_mut(i) else {
            return false;
        };
        let Some(m) = self.monitors.iter().find(|m| m.device == dock.device) else {
            return false;
        };
        let what = crate::trace::label(|| format!("dock layout + draw on {}", dock.device));
        crate::trace::timed(&what, || self.dock_ui.layout(dock, m)).wants_retry()
    }

    /// What follows the layout of the bars: the retry when explorer hung or did not answer (backing off: 1, 2, 4, 8, 16, 30 s,
    /// then one probe message to explorer's tray window, whose callback brings the layout back when explorer answers
    /// again), the guard's list, the z-order.
    fn finish_layout(&mut self, hung: bool) {
        if hung {
            match self.relayout.next_step(|| appbar::explorer_id().map(|e| e.hwnd)) {
                RelayoutStep::Retry(ms) => {
                    log::warn!("explorer's tray window is hung or did not answer: reservations wait, retrying in {ms} ms");
                    arm_relayout(self.hwnd, ms);
                }
                RelayoutStep::Probe { explorer, generation } => {
                    if appbar::probe_explorer(explorer, generation) {
                        log::warn!("explorer still does not answer: no more timed retries; the layout runs when it answers a probe");
                    } else {
                        self.relayout.probe_failed();
                        log::warn!("explorer still does not answer and the probe could not be sent; waiting for ABN_POSCHANGED, TaskbarCreated or a work-area change");
                    }
                }
                RelayoutStep::Wait => log::debug!(
                    "explorer still does not answer: waiting for the probe, ABN_POSCHANGED, TaskbarCreated or a work-area change"
                ),
            }
        } else {
            self.relayout.reset();
        }
        self.sync_guard();
        self.apply_z_order();
        // A bar may show only now: after the hung retry, `TaskbarCreated`, a monitor change, or at the end of the first
        // layout (`on_boot`). Nothing happens when the guard was told already.
        self.report_ready();
    }

    /// One step of the first layout (`start_bars`): one bar per turn of the message loop, so the UI thread never holds
    /// a handler for the whole start-up (explorer's round trips for one reservation take 5 to 100 ms). The last step
    /// does what `reconcile` and `start_bars` do after a layout.
    fn on_boot(&mut self) {
        let Some(mut boot) = self.boot.take() else {
            return;
        };
        let (tops, bars) = (self.top_bars.len(), self.top_bars.len() + self.docks.len());
        let mut stall = Stall::new(boot.hung);
        if boot.next < tops {
            stall.run_for(true, || self.layout_top(boot.next));
        } else if boot.next < bars {
            if boot.next == tops {
                self.prepare_docks();
            }
            let dock_reserves = placement::reserves(self.settings.dock.space);
            stall.run_for(dock_reserves, || self.layout_dock(boot.next - tops));
        }
        boot.hung = stall.stalled();
        // This bar is registered with explorer now (`ABM_NEW`): the guard and `WM_ENDSESSION` must know it before the
        // next step, not only after the last one.
        self.sync_guard();
        boot.next += 1;
        // One more step after the last bar: what follows a layout.
        if boot.next <= bars {
            self.boot = Some(boot);
            msgs::post_boot();
            return;
        }
        if self.docks.is_empty() {
            self.prepare_docks();
        }
        self.finish_layout(boot.hung);
        // The bars exist: read the wallpaper under every strip.
        self.top.request_wallpaper();
        crate::trace::timed("sync fronts", || self.sync_fronts());
        self.restart_watchers();
        self.on_fullscreen();
        self.on_foreground();
        crate::trace::mark("start_bars ends");
        self.open_boot_popover();
    }

    /// `--open-popover`: once the first layout is done and the GPU is ready (a popup draws its overlay on first show).
    fn open_boot_popover(&mut self) {
        if self.boot.is_none() && !crate::glass_window::warming() {
            // The pinned ones first: the popover `--open-popover` opens is a normal one and takes the foreground.
            for kind in std::mem::take(&mut self.boot_pins) {
                self.open_dev_popover(kind, true);
            }
            if let Some(kind) = self.boot_popover.take() {
                self.open_dev_popover(kind, false);
            }
        }
    }

    /// `DBB_APPBAR_ADD` for bars that just registered, `DBB_APPBAR_DEL` for bars that stopped reserving.
    fn sync_guard(&mut self) {
        let guard = self.guard.as_ref();
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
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
                .chain(self.docks.iter())
                .filter(|b| b.appbar.is_registered())
                .map(BarWindow::hwnd)
                .collect();
        }
    }

    fn our_windows(&self) -> Vec<isize> {
        self.top_bars
            .iter()
            .chain(self.docks.iter())
            .flat_map(BarWindow::hwnds)
            .collect()
    }

    fn restart_watchers(&mut self) {
        let ours = self.our_windows();
        self.watchers.restart(&self.monitors, &ours);
    }

    /// Bars of a monitor with a fullscreen app are out of topmost; all others topmost.
    fn apply_z_order(&mut self) {
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            let hidden = self
                .fullscreen
                .get(&bar.device)
                .is_some_and(FullscreenState::hidden);
            bar.set_topmost(!hidden);
            // An auto-hiding dock has no reveal trigger on a monitor with a fullscreen app.
            if bar.kind() == Kind::Dock {
                self.dock_ui.set_fullscreen(bar, hidden);
            }
        }
        // A fullscreen app on a monitor sends its bars back to option B (refraction paused), and its end resumes it.
        self.sync_refraction();
        // Pinned popovers stay above windows like the bars, and go off the screen with a fullscreen app on their monitor.
        self.sync_pinned();
    }

    // --- refraction (M2) ----------------------------------------------------------------------------------------

    /// Tells every bar what refraction depends on: the setting, the environment, whether a fullscreen app runs on its
    /// monitor, and which monitor that is. A bar changes mode (starts, hands over, pauses, stops its source) only when
    /// one of them changed. Menus and popovers hear of the same facts (`popup::set_backdrop_facts`) and refract too.
    fn sync_refraction(&mut self) {
        let on = self.settings.glass.mode == dbb_config::GlassMode::Refraction;
        let env_ok = self.glass_env.refraction_ok();
        crate::popup::set_backdrop_facts(crate::popup::backdrop::Facts {
            setting: on,
            env_ok,
            monitors: self
                .monitors
                .iter()
                .map(|m| (m.device.clone(), m.info()))
                .collect(),
            fullscreen: self.fullscreen_devices(),
        });
        let bars = self
            .top_bars
            .iter_mut()
            .map(|b| (b, true))
            .chain(self.docks.iter_mut().map(|b| (b, false)));
        for (bar, top_bar) in bars {
            // A dock that slides to another monitor, hides or slides in or out of its place (`dock.space = autohide`) is
            // paused like under a fullscreen app (option B shows).
            let hidden = self
                .fullscreen
                .get(&bar.device)
                .is_some_and(FullscreenState::hidden)
                || self.dock_ui.is_paused(bar);
            let monitor = self
                .monitors
                .iter()
                .find(|m| m.device == bar.device)
                .map(MonitorDesc::info);
            let glass = bar.glass();
            // The top bar's backdrop is its own strip (see `refraction::clamp_to_strip`), the dock's the whole monitor.
            glass.set_strip_only(top_bar);
            glass.set_monitor(monitor);
            glass.set_fullscreen(hidden);
            glass.set_refraction(on, env_ok);
        }
        self.after_backdrop();
    }

    /// A retry trigger (unlock, display change): a source that failed starts again.
    fn retry_refraction(&mut self) {
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            bar.glass().retry_refraction();
        }
        crate::popup::retry_refraction();
        self.after_backdrop();
    }

    /// A refraction source has a frame (or its capture closed): every bar takes the frame of its own source.
    fn on_backdrop(&mut self) {
        msgs::take_backdrop();
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            bar.glass().on_backdrop_wake();
        }
        crate::popup::on_backdrop_wake();
        self.after_backdrop();
    }

    /// The deadline timer fired: the capped frame, the first-frame wait or a fade step is due.
    fn on_backdrop_timer(&mut self) {
        if let Some(t) = self.backdrop_timer.as_mut() {
            t.fired();
        }
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            bar.glass().on_backdrop_deadline();
        }
        crate::popup::on_backdrop_deadline();
        self.after_backdrop();
    }

    /// After anything that may have changed what a refraction window waits for: what depends on a scheme that followed
    /// the backdrop is drawn again, and the one deadline timer is set for the earliest deadline (or cancelled).
    fn after_backdrop(&mut self) {
        // The scheme that follows the backdrop is per window (and a cross-fade steps every 16 ms): only the bars whose
        // look changed draw their content again.
        let mut changed: Vec<isize> = Vec::new();
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            if bar.glass().take_look_changed() {
                changed.push(bar.hwnd());
            }
        }
        if !changed.is_empty() {
            // Timed under `DBB_TRACE`: what a fade step costs the UI thread (16 ms apart for 250 ms).
            crate::trace::timed("scheme step: top bars", || {
                self.top
                    .refresh_of(&mut self.top_bars, &self.settings, &changed)
            });
            crate::trace::timed("scheme step: docks", || {
                self.dock_ui.on_look_of(&mut self.docks, &changed)
            });
            // An open menu or popover follows the scheme of its dock (rounded to 0 or 1: it draws once per flip).
            if self.popup_dock.is_some_and(|h| changed.contains(&h)) {
                self.sync_popup_look();
            }
        }
        // The popups' refraction windows wait for the same timer (they scheme and draw themselves, see `popup::Host`).
        let deadline = self
            .top_bars
            .iter_mut()
            .chain(self.docks.iter_mut())
            .filter_map(|b| b.glass().backdrop_deadline())
            .chain(crate::popup::backdrop_deadline())
            .min();
        if let Some(t) = self.backdrop_timer.as_mut() {
            t.set(deadline);
        }
    }

    // --- handlers -----------------------------------------------------------------------------------------------

    fn on_monitors(&mut self) {
        msgs::take_monitors();
        let new = monitors::restrict(monitors::enumerate(), self.only_monitor.as_ref());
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
        self.on_foreground();
        // Pinned popovers: closed with their monitor, laid out again for a new scale or arrangement.
        self.refresh_pinned();
        // A display change is a retry trigger for a refraction source that failed.
        self.retry_refraction();
    }

    fn on_relayout_timer(&mut self) {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_RELAYOUT) };
        self.layout_all();
    }

    /// Explorer handled the probe sent after the retries ran out: it answers again, so the bars are laid out. Posted by the
    /// probe's callback, so this runs on a turn of the loop, never inside that callback.
    fn on_explorer_answered(&mut self, generation: u64) {
        if self.relayout.answered(generation) {
            log::info!("explorer answers again: laying the bars out");
            arm_relayout(self.hwnd, RELAYOUT_QUIET_MS);
        }
    }

    /// `TaskbarCreated`. Explorer restarted: it forgot every app bar, so `ABM_NEW` again for all of them, then the same
    /// strips. Any other sender (a rebroadcast, a DPI change): explorer is the same window and process, the registrations
    /// stand and only `SETPOS` is sent again.
    fn on_taskbar_created(&mut self) {
        let explorer = appbar::explorer_id();
        log::info!("TaskbarCreated: explorer is {explorer:?}; the bars register again unless it is the one they registered with");
        self.relayout.restart(); // a new explorer: the retries start from the short wait again, an old probe is forgotten
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            bar.appbar.taskbar_created(explorer);
        }
        self.dock_message(dock_wm::TASKBAR, WPARAM(0), LPARAM(0));
        self.layout_all();
    }

    fn on_fullscreen(&mut self) {
        msgs::take_fullscreen();
        self.judge_fullscreen();
        self.apply_z_order();
        self.update_follow();
    }

    /// Judges every monitor again by its front window (`fullscreen::evaluate`) and moves its state. `true`: a monitor got a
    /// fullscreen app (its bars must drop out of topmost; a monitor that lost one waits for the restore timer).
    fn judge_fullscreen(&mut self) -> bool {
        let reading = self.read_windows();
        self.judge_fullscreen_with(&reading)
    }

    /// The foreground window and the front window of each monitor, read once (a handful of calls) for whoever needs them.
    fn read_windows(&self) -> fullscreen::Reading {
        fullscreen::Reading::read(&self.monitors, self.apps.as_ref().map(Tracker::model))
    }

    /// [`App::judge_fullscreen`] on a reading made by the caller.
    fn judge_fullscreen_with(&mut self, reading: &fullscreen::Reading) -> bool {
        let now = reading.judge(&self.monitors);
        let (mut start_timer, mut hide) = (false, false);
        for (m, now) in self.monitors.iter().zip(now) {
            let state = self.fullscreen.entry(m.device.clone()).or_default();
            match state.observe(now) {
                Step::Hide => {
                    log::info!("fullscreen app on {}: bars drop out of topmost", m.device);
                    hide = true;
                }
                Step::StartRestore => start_timer = true,
                _ => {}
            }
        }
        if start_timer {
            // SAFETY: our own window and timer id.
            unsafe {
                SetTimer(
                    Some(self.hwnd),
                    TIMER_FULLSCREEN_RESTORE,
                    RESTORE_DELAY_MS,
                    None,
                )
            };
        }
        hide
    }

    /// The foreground window changed, moved, hid or showed (the fullscreen watcher's hooks), the window model changed (a
    /// window came, went, was minimised or moved to another monitor), or the docks or monitors changed: the auto-hiding
    /// docks judge whether the front window of their monitor covers them (`dock::dodge`), and every monitor is judged for a
    /// fullscreen app again by its own front window (`fullscreen::judge`): a game that was behind the focus when it ended or
    /// was minimised is noticed here, the foreground hooks never hear of it.
    fn on_foreground(&mut self) {
        msgs::take_foreground();
        // One read of the windows for both rules.
        let reading = self.read_windows();
        if self.judge_fullscreen_with(&reading) {
            self.apply_z_order();
            self.update_follow();
        }
        self.sync_start_open();
        self.read_foreground(&reading);
        // A maximise or snap (shell hook): the rectangle may not be final yet, read once more shortly. One-shot, set
        // only by those messages.
        if msgs::take_foreground_settle() {
            // SAFETY: our own window and timer id; setting it again restarts it.
            unsafe {
                SetTimer(
                    Some(self.hwnd),
                    TIMER_FOREGROUND_SETTLE,
                    FOREGROUND_SETTLE_MS,
                    None,
                )
            };
        }
    }

    /// Start opened or closed (the foreground window is or was its host): the hover labels of the docks hide and come back,
    /// and a dock menu that waited for Start to close opens (`dock::start_gate`). One read per foreground event.
    fn sync_start_open(&mut self) {
        let open = top_bar::start_is_front();
        crate::dock::menus::on_foreground(open);
        if crate::dock::start_gate::set_start_open(open) != open {
            self.dock_ui.start_changed(&mut self.docks, !open, open);
        }
    }

    /// The second read of [`App::on_foreground`].
    fn on_foreground_settle_timer(&mut self) {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FOREGROUND_SETTLE) };
        if !self.docks.is_empty() {
            let reading = self.read_windows();
            self.read_foreground(&reading);
        }
    }

    /// Hands the docks the front windows of `reading`.
    fn read_foreground(&mut self, reading: &fullscreen::Reading) {
        // Read in every mode, not only `autohide`: a dock switched into it later finds the answer in the cache.
        if !self.docks.is_empty() {
            if self.apps.is_none() {
                // Without the tracker there is no front window for a monitor the focus is not on: a dock there is judged
                // by the foreground window alone. Said once, not at every read.
                static NO_TRACKER: std::sync::Once = std::sync::Once::new();
                NO_TRACKER.call_once(|| log::warn!("dock cover: no window tracker; only the foreground window decides when a dock hides"));
            }
            self.dock_ui
                .set_front(&mut self.docks, dodge::read(reading.behind(&self.monitors)));
        }
    }

    fn on_restore_timer(&mut self) {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FULLSCREEN_RESTORE) };
        let now = fullscreen::evaluate(&self.monitors, self.apps.as_ref().map(Tracker::model));
        for (m, now) in self.monitors.iter().zip(now) {
            if let Some(state) = self.fullscreen.get_mut(&m.device) {
                if state.restore_due(now) == Step::Restore {
                    log::info!("fullscreen app left {}: bars topmost again", m.device);
                }
            }
        }
        self.apply_z_order();
        self.update_follow();
    }

    // --- the dock follows the cursor (W13) ----------------------------------------------------------------------

    /// Starts or stops the cursor source and tells the dwell rule where the dock is. Cheap when nothing changed: called
    /// after every reconcile and every fullscreen re-evaluation.
    fn update_follow(&mut self) {
        let fullscreen = self.fullscreen.values().any(FullscreenState::hidden);
        let want = follow::wanted(
            &self.settings.dock,
            self.monitors.len(),
            !self.docks.is_empty(),
            fullscreen,
        );
        // Where the dock is, or is heading to while it slides.
        let home = self.docks.first().and_then(|d| {
            let device = self.dock_ui.sliding_to(d).unwrap_or(&d.device);
            self.monitor(device).map(|m| m.handle)
        });
        let wake = self.follow.sync(want, home, msgs::post_cursor);
        self.apply_follow_wake(wake);
        if want {
            // The cursor may already be on another monitor (the setting was just switched on).
            self.on_cursor_check();
        }
    }

    fn apply_follow_wake(&self, wake: dbb_win::cursor_monitor::Wake) {
        use dbb_win::cursor_monitor::Wake;
        match wake {
            Wake::None => {}
            // SAFETY: our own window and timer id; setting the same id again restarts it.
            Wake::Arm(ms) => unsafe {
                SetTimer(Some(self.hwnd), TIMER_FOLLOW, ms, None);
            },
            // SAFETY: as above.
            Wake::Cancel => unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_FOLLOW);
            },
        }
    }

    /// The source's trailing check: where is the cursor now?
    fn on_cursor_check(&mut self) {
        if self.follow.is_on() {
            let wake = self.follow.on_cursor(&self.monitors);
            self.apply_follow_wake(wake);
        }
    }

    /// The cursor stayed on another monitor for the dwell, or the timer is asking again.
    fn on_follow_timer(&mut self) {
        use dbb_win::cursor_monitor::Due;
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FOLLOW) };
        if !self.follow.is_on() {
            return;
        }
        match self.follow.due(&self.monitors) {
            Due::Nothing => {}
            Due::Rearm(ms) => self.apply_follow_wake(dbb_win::cursor_monitor::Wake::Arm(ms)),
            Due::Move(handle) => {
                let target = self.monitors.iter().find(|m| m.handle == handle).cloned();
                if let (Some(dock), Some(to)) = (self.docks.first_mut(), target) {
                    log::info!("dock follows the cursor to {}", to.device);
                    self.dock_ui.move_to(dock, &to);
                    // The slide began (its source pauses now, not a message later) or the dock jumped (animations off:
                    // refraction is made again for its new monitor).
                    self.sync_follow_after_slide();
                    self.apply_z_order();
                }
            }
        }
    }

    /// `--sim-cursor`: the next step of the development script is due; arms the one after it.
    fn on_sim_cursor_timer(&mut self) {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_SIM_CURSOR) };
        self.follow.script_step();
        self.arm_sim_cursor();
        self.on_cursor_check();
    }

    fn arm_sim_cursor(&self) {
        if let Some(ms) = self.follow.script_wait_ms() {
            // SAFETY: our own window and timer id; a one-shot, armed again by its handler.
            unsafe { SetTimer(Some(self.hwnd), TIMER_SIM_CURSOR, ms, None) };
        }
    }

    /// The look of the bars now: `glass.*` from the settings, the theme, transparency and high contrast from Windows.
    fn look(&self) -> crate::glass_window::Look {
        render::look(&self.settings.glass, &self.glass_env)
    }

    /// The look of a bar of `kind`: the same for all, except that a top bar's glass strip has its own opacity.
    fn look_of(&self, kind: Kind) -> crate::glass_window::Look {
        match kind {
            Kind::TopBar => {
                render::top_bar_look(self.look(), self.settings.top_bar.background_opacity)
            }
            Kind::Dock => self.look(),
        }
    }

    /// The look of a menu or popover opening at `anchor`: the look of the dock on that anchor's monitor
    /// (`render::popup_look`). Remembers the dock, so the popup follows its scheme while it is open (`sync_popup_look`).
    fn popup_look(&mut self, anchor: crate::popup::Anchor) -> crate::glass_window::Look {
        let (x, y) = crate::popup::screen::anchor_point(anchor);
        let device = monitor_at(&self.monitors, x, y);
        self.popup_dock = device
            .and_then(|device| self.docks.iter().find(|d| d.device == device))
            .map(BarWindow::hwnd);
        self.popup_look_now()
    }

    /// The look the open popup should have now: that of its dock (`popup_dock`), the bars' own without one.
    fn popup_look_now(&self) -> crate::glass_window::Look {
        let dock = self
            .popup_dock
            .and_then(|h| self.docks.iter().find(|d| d.hwnd() == h));
        render::popup_look(self.look(), dock.map(BarWindow::look))
    }

    /// An open popup takes the look it should have now (it draws again only if that differs from the one it has). Only
    /// where the look may have changed: after a system or settings change, and when the scheme of its dock moved.
    fn sync_popup_look(&self) {
        if crate::popup::any_open() {
            crate::popup::set_look(self.popup_look_now());
        }
    }

    /// A system setting changed (transparency, theme, high contrast, animations) or the GPU device was lost: every bar
    /// takes the new look and draws again, and a GPU side that failed or was lost is built again.
    /// The power notification brought the energy-saver value. The registration's own first notification (and any repeat)
    /// carries what the app already knows: only a change reads the system again.
    fn on_energy_saver(&mut self, on: bool) {
        if self.glass_env.energy_saver != on {
            msgs::post_system();
        }
        self.energy_saver = Some(on);
    }

    fn on_system(&mut self) {
        use crate::glass_window::WarmFailure;
        // A warm-up that failed is started again once; the second failure ends the UI (never a device made on this thread).
        match crate::glass_window::settle_warm_failure() {
            WarmFailure::None => {}
            WarmFailure::Retried => {
                self.warm_slow_seen = false;
                // SAFETY: our own window and timer id; a one-shot, killed when the warm-up ends or fires.
                unsafe {
                    SetTimer(
                        Some(self.hwnd),
                        TIMER_WARM_DEADLINE,
                        crate::glass_window::WARM_SLOW_MS,
                        None,
                    )
                };
            }
            WarmFailure::Failed => {
                // SAFETY: our own window and timer id.
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_WARM_DEADLINE) };
                self.quit(Quit::Fatal);
                return;
            }
        }
        self.glass_env = render::Env::read(
            self._system.as_ref().map(SystemWatch::snapshot),
            self.energy_saver,
        );
        log::debug!(
            "system settings: {:?}; device lost: {}",
            self.glass_env,
            crate::glass_window::device_lost()
        );
        if !crate::glass_window::warming() {
            // SAFETY: our own window and timer id; killing a timer that is not set fails, which is fine.
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_WARM_DEADLINE) };
        }
        let (top_look, dock_look) = (self.look_of(Kind::TopBar), self.look_of(Kind::Dock));
        // The environment first (transparency, high contrast, energy saver may end refraction), then each bar's refresh,
        // which also retries a source that failed.
        self.sync_refraction();
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            let look = if bar.kind() == Kind::TopBar {
                top_look
            } else {
                dock_look
            };
            let what =
                crate::trace::label(|| format!("apply_system on {:?} {}", bar.kind(), bar.device));
            crate::trace::timed(&what, || bar.apply_system(look));
        }
        // The text and plate colours follow the scheme.
        crate::trace::timed("top.refresh", || {
            self.top.refresh(&mut self.top_bars, &self.settings)
        });
        crate::trace::timed("dock on_look", || self.dock_ui.on_look(&mut self.docks));
        self.sync_animations();
        // A system change (theme, transparency, high contrast) reaches an open popup too.
        self.sync_popup_look();
        // High contrast on or off, or another theme: the popovers read its colours when they were built, so a pinned one
        // (it outlives the change) is made again if they differ. Nothing is done when no popover is pinned.
        self.refresh_pinned();
        // The end of the GPU warm-up lands here too: a popup opened meanwhile draws its overlay now.
        crate::popup::redraw();
        self.report_ready();
        self.open_boot_popover();
    }

    /// The GPU warm-up is still running at a deadline. A slow one (a cold driver cache took 17.5 s) is waited for off the
    /// UI thread, never replaced by a device made here: the UI thread must keep answering the guard's `WM_NULL` check
    /// and explorer's messages. Meanwhile the guard keeps the Windows taskbar, because it hides it only when a bar is
    /// visible (`report_ready`). One that is stuck ends the UI with an error: the guard starts a new one or gives up.
    fn on_warm_deadline(&mut self) {
        use crate::glass_window::WarmStep;
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_WARM_DEADLINE) };
        match crate::glass_window::warm_step(crate::glass_window::warming(), self.warm_slow_seen) {
            WarmStep::Over => {}
            WarmStep::Slow { rearm_ms } => {
                self.warm_slow_seen = true;
                log::warn!(
                    "GPU warm-up still running after {} ms: waiting for it off the UI thread; the Windows taskbar stays until a bar shows",
                    crate::glass_window::WARM_SLOW_MS
                );
                // SAFETY: our own window and timer id; a one-shot, killed when the warm-up ends (`on_system`) or fires.
                unsafe { SetTimer(Some(self.hwnd), TIMER_WARM_DEADLINE, rearm_ms, None) };
            }
            WarmStep::Fatal => {
                log::error!(
                    "GPU warm-up still running after {} ms: it is stuck; the UI leaves",
                    crate::glass_window::WARM_FATAL_MS
                );
                crate::glass_window::abandon_warm_up();
                self.quit(Quit::Fatal);
            }
        }
    }

    /// The machine goes to sleep or wakes up. The time spent asleep is not the warm-up's: the deadlines start over
    /// (`warm_restart`), at the suspend (no timer fires on the way down) and again at the resume.
    fn on_power_change(&mut self, resumed: bool) {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_WARM_DEADLINE) };
        if !resumed {
            return;
        }
        if let Some(ms) = crate::glass_window::warm_restart(crate::glass_window::warming()) {
            self.warm_slow_seen = false;
            // SAFETY: our own window and timer id; a one-shot, killed when the warm-up ends or fires.
            unsafe { SetTimer(Some(self.hwnd), TIMER_WARM_DEADLINE, ms, None) };
        }
    }

    /// `DBB_UI_READY`, once: a bar is on the screen (or there is none to show), so the guard may hide the Windows
    /// taskbar. Until then it keeps it: a cold GPU start can take 20 s without any bar.
    ///
    /// Called wherever a bar can appear: the end of every layout (`finish_layout`: the first one, a retry after explorer
    /// hung, `TaskbarCreated`, a monitor change) and the end of the GPU warm-up (`on_system`). "None to show" is what the
    /// settings and monitors ask for (`monitors::wanted`), not how many bars exist: a bar that could not be made is not
    /// "none wanted". Without any monitor nothing can show either, so that is not ready.
    fn report_ready(&mut self) {
        if self.ready.sent {
            return;
        }
        let dock_now = self.docks.first().map(|d| d.device.as_str());
        let nothing_to_show = monitors::none_wanted(&self.monitors, &self.policy(), dock_now);
        let shown = self
            .top_bars
            .iter()
            .chain(self.docks.iter())
            .filter(|b| b.is_shown())
            .count();
        if !self.ready.poll(self.boot.is_some(), nothing_to_show, shown) {
            return;
        }
        crate::trace::mark("a bar is visible: the guard may hide the Windows taskbar");
        if let Some(g) = &self.guard {
            g.ui_ready(self.hwnd.0 as isize);
        }
    }

    // --- top bars (W7b) -----------------------------------------------------------------------------------------

    /// A forwarded mouse message of an input window: the top bars take the ones of their windows. A move arrives
    /// coalesced (`take_move`), every other message carries its own window.
    fn on_input(&mut self, wp: usize, lp: isize) {
        let (window, msg) = crate::glass_window::unpack_input(wp);
        let (window, lp) = if msg == WM_MOUSEMOVE {
            match crate::glass_window::take_move() {
                Some(m) => m,
                None => return,
            }
        } else {
            (window, lp)
        };
        if self
            .top
            .on_mouse(window, msg, lp, &mut self.top_bars, &self.settings)
        {
            return;
        }
        // Not a top bar's window: the dock's.
        self.dock_ui.on_forwarded(&mut self.docks, window, msg, lp);
        // An auto-hiding dock may have started to reveal or hide: its refraction source follows.
        self.sync_follow_after_slide();
    }

    /// The window model changed its front apps or titles (`Delta::front`) or bars were laid out: every top bar shows the
    /// front app of its monitor. Called by the owner of the window tracker (W7a) with its model.
    #[allow(dead_code)] // first caller: the dock's tracker handler (W7a)
    pub(crate) fn sync_top_fronts(&mut self, model: &crate::apps::Model) {
        self.top
            .sync_fronts(&mut self.top_bars, &self.settings, model, &self.monitors);
    }

    // --- menus (W14) --------------------------------------------------------------------------------------------

    /// A bar or the dock asked for a menu: build it from the settings and the window model and open it.
    fn on_menu_open(&mut self) {
        let Some(pending) = crate::menus::take_pending() else {
            return;
        };
        // Titles of windows that are not in front are not followed event by event: read them now, for the window list.
        if let Some(delta) = self.apps.as_mut().map(Tracker::refresh_titles) {
            if delta.front {
                self.sync_fronts();
            }
        }
        let model = self.apps.as_ref().map(Tracker::model);
        let guarded = self.guard.is_some();
        let Some(opened) = crate::menus::build(pending, &self.settings, model, guarded) else {
            self.dock_ui.menu_closed(&mut self.docks);
            return;
        };
        let look = self.popup_look(opened.anchor);
        let ctx = crate::menu::Context {
            host: &self.host,
            look,
        };
        let hands_over = opened.hands_over();
        match crate::menu::open(&ctx, opened.model, opened.anchor, self.hwnd, hands_over) {
            Ok(()) => crate::menus::set_active(Some(opened.ctx)),
            Err(e) => {
                crate::menus::set_active(None);
                self.dock_ui.menu_closed(&mut self.docks);
                log::warn!("menu: {e}");
            }
        }
    }

    /// The user picked row `id` of the open menu.
    fn on_menu_pick(&mut self, id: u32) {
        let Some(ctx) = crate::menus::take_active() else {
            return;
        };
        crate::menus::perform(crate::menus::resolve(id, &ctx, &self.settings));
    }

    /// The clock or the dbb menu's About row asked for a popover: open it.
    fn on_popover_open(&mut self) {
        let Some(request) = crate::popover::take_pending() else {
            return;
        };
        self.open_popover(request);
    }

    fn open_popover(&mut self, request: crate::popover::Request) {
        self.open_popover_as(request, false);
    }

    /// `pinned`: opens pinned at once (`--pin-popover`).
    fn open_popover_as(&mut self, request: crate::popover::Request, pinned: bool) {
        let look = self.popup_look(request.anchor());
        let ctx = crate::popover::Context {
            host: &self.host,
            look,
        };
        let version = env!("CARGO_PKG_VERSION");
        // A pinned popover on a monitor with a fullscreen app starts hidden.
        let result = if pinned {
            crate::popover::open_pinned(&ctx, request, version, &self.fullscreen_devices())
        } else {
            crate::popover::open(&ctx, request, version)
        };
        if let Err(e) = result {
            log::warn!("popover: {e}");
            // The menu that asked for it left the foreground to be handed over: nobody will take it, so give it back.
            crate::popup::return_handover();
            // No popup will close later: an auto-hiding dock that the menu held open lets go.
            self.dock_ui.menu_closed(&mut self.docks);
        }
    }

    /// The pinned popovers follow the monitors and fullscreen apps (`popup::sync_pinned`): one on a monitor that is gone
    /// closes, one on a monitor with a fullscreen app is hidden until it ends.
    fn sync_pinned(&self) {
        let present: Vec<String> = self.monitors.iter().map(|m| m.device.clone()).collect();
        crate::popup::sync_pinned(&present, &self.fullscreen_devices());
    }

    /// The devices with a fullscreen app that hides the bars.
    fn fullscreen_devices(&self) -> Vec<String> {
        self.fullscreen
            .iter()
            .filter(|(_, s)| s.hidden())
            .map(|(device, _)| device.clone())
            .collect()
    }

    /// The monitors or the high-contrast theme changed (resolution, scale, arrangement, work area, colours): pinned
    /// popovers on a monitor that is gone close; the ones whose monitor changed scale or work area, or that were built
    /// with other high-contrast colours, are made again (the others are left alone).
    fn refresh_pinned(&mut self) {
        if crate::popup::pinned_ids().is_empty() {
            return;
        }
        self.sync_pinned();
        let look = self.popup_look_now();
        let ctx = crate::popover::Context {
            host: &self.host,
            look,
        };
        crate::popover::relayout_pinned(
            &ctx,
            env!("CARGO_PKG_VERSION"),
            &self.fullscreen_devices(),
        );
        self.sync_pinned();
    }

    /// `--open-popover` and `--pin-popover`: opens `kind` under where its bar item is, on the first top bar (desktop
    /// checks), `pinned` or as a normal popover.
    fn open_dev_popover(&mut self, kind: DevPopover, pinned: bool) {
        let Some(bar) = self.top_bars.first_mut() else {
            log::warn!("--open-popover/--pin-popover: no top bar");
            return;
        };
        let strip = bar.glass().rect();
        let (left, right) = match kind {
            DevPopover::Calendar => (strip.right - 140, strip.right - 10),
            DevPopover::About => (strip.left + 10, strip.left + 50),
            // The network glyph sits left of the clock ("Sat 5 Dec 12:05" is about 120 px) and the bell, the speaker left of it.
            DevPopover::Network => (strip.right - 200, strip.right - 168),
            DevPopover::Volume => (strip.right - 232, strip.right - 200),
            DevPopover::Battery => (strip.right - 264, strip.right - 232),
            DevPopover::Tray => (strip.right - 296, strip.right - 264),
        };
        let item = Rect {
            left,
            top: strip.top + 4,
            right,
            bottom: strip.bottom - 4,
        };
        let (below, centred) = (
            crate::popup::Anchor::Below(item),
            crate::popup::Anchor::BelowCentred(item),
        );
        self.open_popover_as(
            match kind {
                DevPopover::Calendar => crate::popover::Request::Calendar { anchor: centred },
                DevPopover::About => crate::popover::Request::About { anchor: below },
                DevPopover::Volume => crate::popover::Request::Volume { anchor: centred },
                DevPopover::Network => crate::popover::Request::Network { anchor: centred },
                DevPopover::Battery => crate::popover::Request::Battery { anchor: centred },
                DevPopover::Tray => crate::popover::Request::Tray { anchor: centred },
            },
            pinned,
        );
    }

    // --- volume (M3) ---------------------------------------------------------------------------------------------

    /// The audio worker reported a change: the speaker on the bars and an open volume popover follow.
    fn on_audio(&mut self) {
        msgs::take_audio();
        self.top.on_audio(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// `top_bar.volume` decides whether the audio worker runs: nothing listens to Core Audio while the item is off.
    fn sync_audio(&mut self) {
        if self.settings.top_bar.volume {
            crate::volume::start();
        } else {
            crate::volume::stop();
        }
        self.top.on_audio(&mut self.top_bars, &self.settings);
        // An open volume popover closes when the item went off (it sees the device is gone).
        crate::popup::content_changed();
    }

    // --- network (M3) --------------------------------------------------------------------------------------------

    /// The network worker reported a change: the glyph on the bars and an open network popover follow.
    fn on_network(&mut self) {
        msgs::take_network();
        self.top.on_network(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// `top_bar.network` decides whether the network worker runs: nothing listens to the network while the item is off.
    /// An open network popover is told too (it closes when there is no state left).
    fn sync_network(&mut self) {
        if self.settings.top_bar.network {
            crate::network::start();
        } else {
            crate::network::stop();
        }
        self.top.on_network(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    // --- battery (M3) --------------------------------------------------------------------------------------------

    /// The power state changed (a power broadcast, or the power mode callback): the item on the bars and an open battery
    /// popover follow. Cheap while the machine has no battery: two `GetSystemPowerStatus` calls and a comparison (nothing is registered).
    fn on_battery(&mut self) {
        self.listen_battery();
        self.top.on_battery(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// The battery notifications and the power mode callback run while `top_bar.battery` is on and the machine has a
    /// battery (`battery::listens`); `PBT_APMPOWERSTATUSCHANGE` needs no registration and comes here when a battery
    /// appears or goes away. Both calls are harmless when the state is the wanted one already.
    fn listen_battery(&mut self) {
        let listen =
            crate::battery::listens(self.settings.top_bar.battery, &dbb_win::power::status());
        if let Some(t) = &mut self.triggers {
            t.set_battery(listen);
        }
        if listen {
            crate::battery::start();
        } else {
            crate::battery::stop();
        }
    }

    /// `top_bar.battery` changed: an open battery popover is told too (it closes when the item is gone).
    fn sync_battery(&mut self) {
        crate::battery::set_item_on(self.settings.top_bar.battery);
        self.on_battery();
    }

    // --- tray (M3) -----------------------------------------------------------------------------------------------

    /// The tray host's thread reported a change (an icon came, went, changed, or its app died): the chevron on the bars and an
    /// open tray popover follow.
    fn on_tray(&mut self) {
        msgs::take_tray();
        self.top.on_tray(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// `top_bar.tray` decides whether dbb hosts the notification area: on, the host window exists and apps are told to add
    /// their icons again; off, the window goes and apps add them to explorer again (`tray::sync`). Nothing runs while it is off.
    /// `sync` only asks: the host's thread makes or destroys its window and tells us ([`Self::on_tray_host`]).
    fn sync_tray(&mut self) {
        let skip: Vec<u32> = self
            .guard
            .as_ref()
            .map(GuardLink::pid)
            .filter(|p| *p != 0)
            .into_iter()
            .collect();
        if let Some(on) = crate::tray::sync(self.settings.top_bar.tray, &skip) {
            if let Some(g) = &self.guard {
                g.tray_hosting(on);
            }
        }
        self.top.on_tray(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// The tray host's thread made its window (`DBB_TRAY_HOSTING` 1: if this process dies now, the guard tells the apps to go
    /// back to explorer) or is gone (0; also when it ended on its own). The lifecycle moves on, and a host that was closed
    /// while it was wanted again is started now.
    fn on_tray_host(&mut self, gen: u64, event: u32) {
        if let Some(on) = crate::tray::on_host_event(gen, event) {
            if let Some(g) = &self.guard {
                g.tray_hosting(on);
            }
        }
        self.top.on_tray(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// The settings folder changed: re-read the file and apply the difference (7.1).
    fn on_settings_signal(&mut self) {
        crate::trace::count("settings-signal", 0);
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
            self.on_foreground();
        } else if plan.layout {
            self.layout_all();
            // A taller or smaller strip covers other pixels of the wallpaper.
            if keys
                .iter()
                .any(|k| k == "top_bar.scale" || k == "top_bar.height_px")
            {
                self.top.request_wallpaper();
            }
        }
        if plan.look {
            let (top_look, dock_look) = (self.look_of(Kind::TopBar), self.look_of(Kind::Dock));
            for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
                bar.set_look(if bar.kind() == Kind::TopBar {
                    top_look
                } else {
                    dock_look
                });
            }
            // `glass.mode` is one of the keys: refraction starts or stops here.
            self.sync_refraction();
            self.top.refresh(&mut self.top_bars, &self.settings);
            self.dock_ui.on_look(&mut self.docks);
            self.sync_popup_look();
        }
        if keys.iter().any(|k| k == "top_bar.volume") {
            self.sync_audio();
        }
        if keys.iter().any(|k| k == "top_bar.network") {
            self.sync_network();
        }
        if keys.iter().any(|k| k == "top_bar.battery") {
            self.sync_battery();
        }
        if keys.iter().any(|k| k == "top_bar.tray") {
            self.sync_tray();
        } else if keys.iter().any(|k| k == "top_bar.tray_expanded") {
            // The chevron wrote it (the bars show it already) or the file was edited: the row shows or hides its icons.
            self.top.on_tray(&mut self.top_bars, &self.settings);
        }
        // What the top bar shows: the title, the notification icon, the clock format.
        if keys.iter().any(|k| {
            k.starts_with("clock.")
                || k == "top_bar.window_title"
                || k == "top_bar.notification_icon"
        }) {
            self.top.on_settings(&mut self.top_bars, &self.settings);
        }
    }

    /// The dbb menu's "Show Windows taskbar": the guard owns the taskbar, so it is asked. Nothing without a guard.
    fn reveal_taskbar(&self, point: Option<(i32, i32)>) {
        if let Some(g) = &self.guard {
            g.reveal_taskbar(point);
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
            Quit::Fatal => self.exit_code = EXIT_FATAL,
        }
        // SAFETY: a plain call; ends the message loop of this thread.
        unsafe { PostQuitMessage(0) };
    }

    /// Everything that must end before the process does: watchers, bars (each takes its reservation back), windows.
    fn shutdown(&mut self) {
        // First: the popups' windows (pinned ones too) must go while the thread's state is alive, not in its destructor.
        crate::popup::dismiss_all();
        self.watchers.stop();
        self.follow = Follow::default();
        self.apps = None;
        for bar in std::mem::take(&mut self.top_bars) {
            self.retire(bar);
        }
        for dock in std::mem::take(&mut self.docks) {
            self.retire(dock);
        }
        crate::glass_window::release();
        crate::volume::stop();
        crate::network::stop();
        crate::battery::stop();
        // The host's window goes and the apps are told (bounded wait), then the guard: it has nothing left to undo. A host that
        // did not end in time leaves the guard at 1, so the guard tells the apps when this process is gone.
        if crate::tray::shutdown() {
            if let Some(g) = &self.guard {
                g.tray_hosting(false);
            }
        }
        self.watch = None;
        self._system = None;
        self.backdrop_timer = None;
        self.triggers = None;
    }
}

/// The tag of a job the message loop itself starts (the settings folder or the guard process was signalled), for the log.
const LOOP_WAKE: Tag = Tag(0, 0);

enum Wake {
    Settings,
    Guard,
    /// The refraction deadline timer fired.
    Backdrop,
    Messages,
}

/// The handles of this turn of the loop, in wait order.
fn wait_set() -> Vec<(Wake, HANDLE)> {
    APP.with(|serial| {
        serial
            .peek(|app| {
                let mut set = Vec::new();
                if let Some(w) = &app.watch {
                    set.push((Wake::Settings, w.handle()));
                }
                if let Some(h) = app.guard.as_ref().and_then(GuardLink::process) {
                    set.push((Wake::Guard, h));
                }
                if let Some(t) = &app.backdrop_timer {
                    set.push((Wake::Backdrop, t.handle()));
                }
                set
            })
            .unwrap_or_default()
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
        let r = unsafe {
            MsgWaitForMultipleObjectsEx(list, INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        if r == WAIT_FAILED {
            log::error!(
                "MsgWaitForMultipleObjectsEx failed: {}",
                windows::core::Error::from_thread()
            );
            return;
        }
        let wake = match r.0.checked_sub(WAIT_OBJECT_0.0).map(|i| i as usize) {
            Some(i) if i < set.len() => &set[i].0,
            _ => &Wake::Messages,
        };
        crate::trace::count(
            "loop",
            match wake {
                Wake::Messages => 0,
                Wake::Settings => 1,
                Wake::Guard => 2,
                Wake::Backdrop => 3,
            },
        );
        match wake {
            Wake::Messages => {
                if pump() {
                    return;
                }
            }
            Wake::Settings => {
                with_app(LOOP_WAKE, |a| a.on_settings_signal());
            }
            Wake::Backdrop => {
                with_app(LOOP_WAKE, |a| a.on_backdrop_timer());
                if pump() {
                    return;
                }
            }
            Wake::Guard => {
                // A `DBB_QUIT_ALL` we posted ourselves is already on its way; the guard handle only matters when it
                // died on its own.
                with_app(LOOP_WAKE, |a| a.quit(Quit::GuardGone));
                if pump() {
                    return;
                }
            }
        }
    }
}

/// Runs the UI until it quits. Returns the process exit code: 0, or 3 for "restart".
pub fn run(mode: Mode, dev: DevOpts) -> Result<u32, String> {
    crate::trace::mark("run begins");
    let hwnd = create_app_window()?;
    // SAFETY: a plain call with a literal.
    TASKBAR_CREATED.store(
        unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        Ordering::Relaxed,
    );
    msgs::set_app_hwnd(hwnd.0 as isize);
    // The input windows of the bars forward their mouse messages as this one (W7b top bars, W7a dock).
    crate::glass_window::set_input_message(crate::dock::wm::INPUT);

    let host = match crate::trace::timed("CompHost::new", CompHost::new) {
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
    let system = match crate::trace::timed("SystemWatch::new", || {
        SystemWatch::new(|_| msgs::post_system())
    }) {
        Ok(s) => Some(s),
        Err(e) => {
            log::warn!("UISettings watch: {e}");
            None
        }
    };
    // Every start: `dock.pinned` is synced with the Windows taskbar pins (`actions::pin_sync`), before the settings load.
    let _ = crate::trace::timed("sync_pins", crate::actions::sync_pins);
    let mut dock_ui = DockUi::new(hwnd.0 as isize);
    dock_ui.set_dev_label(dev.show_label);
    let app = App {
        hwnd,
        host,
        guard,
        settings: crate::trace::timed("settings load", settings_watch::load_initial),
        watch: SettingsWatch::new(),
        glass_env: render::Env::read(system.as_ref().map(SystemWatch::snapshot), None),
        energy_saver: None,
        _system: system,
        monitors: Vec::new(),
        top_bars: Vec::new(),
        top: top_bar::TopBars::new(),
        docks: Vec::new(),
        apps: None,
        dock_ui,
        fullscreen: HashMap::new(),
        watchers: Watchers::default(),
        follow: Follow::new(dev.sim_cursor),
        exit_code: 0,
        only_monitor: dev.only_monitor,
        backdrop_timer: OneShot::new()
            .map_err(|e| log::warn!("refraction deadline timer: {e}"))
            .ok(),
        triggers: Some(Triggers::register(hwnd)),
        boot: None,
        boot_popover: dev.open_popover,
        boot_pins: dev.pin_popovers.clone(),
        warm_slow_seen: false,
        ready: ReadyGate::default(),
        popup_dock: None,
        relayout: RelayoutBackoff::default(),
    };
    APP.with(|serial| serial.set(app));
    with_app(LOOP_WAKE, move |a| {
        a.start_bars();
        a.arm_sim_cursor();
        a.sync_audio();
        a.sync_network();
        a.sync_battery();
        a.sync_tray();
    });
    if let Some(secs) = dev.run_secs {
        // SAFETY: our own window; a one-shot timer, killed when it fires.
        unsafe { SetTimer(Some(hwnd), TIMER_RUN_END, secs.saturating_mul(1000), None) };
    }

    message_loop();

    let code = APP.with(|serial| {
        let mut app = serial.take();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_taskbar_goes_only_when_a_bar_is_visible_or_there_is_none_to_wait_for() {
        // A slow GPU start: bars are wanted, none is shown (strips reserved, nothing drawn): the Windows taskbar stays.
        assert!(!ReadyGate::default().poll(false, false, 0));
        // The first bar showed: the guard may hide it (one monitor ready is enough).
        assert!(ReadyGate::default().poll(false, false, 1));
        assert!(ReadyGate::default().poll(false, false, 2));
        // `top_bar.enabled` and `dock.enabled` both off: nothing will ever show.
        assert!(ReadyGate::default().poll(false, true, 0));
        // The first layout is not over.
        assert!(!ReadyGate::default().poll(true, false, 1));
        assert!(!ReadyGate::default().poll(true, true, 0));
    }

    #[test]
    fn bars_wanted_but_none_made_are_not_ready() {
        // Every `create_bar` failed (or the monitors are gone): 0 bars exist, but the settings want some. Not "both
        // disabled": the Windows taskbar stays, the guard's 90 s timeout restarts the UI or restores for good.
        let mut gate = ReadyGate::default();
        assert!(!gate.poll(false, false, 0));
        assert!(!gate.sent);
    }

    #[test]
    fn a_bar_shown_by_a_later_layout_sends_ready_once() {
        let mut gate = ReadyGate::default();
        // The end of the first layout: explorer hung, no bar is placed or shown.
        assert!(!gate.poll(false, false, 0));
        // The 1 s retry (or TaskbarCreated, a monitor change, the end of the warm-up) shows one.
        assert!(gate.poll(false, false, 1));
        // Every later layout asks again: nothing more goes out.
        assert!(!gate.poll(false, false, 1));
        assert!(!gate.poll(false, false, 2));
    }

    fn monitor(device: &str, left: i32, right: i32) -> MonitorDesc {
        MonitorDesc {
            device: device.into(),
            handle: 1,
            rect: Rect {
                left,
                top: 0,
                right,
                bottom: 1080,
            },
            dpi: 96,
            refresh_hz: 60,
            primary: left == 0,
        }
    }

    #[test]
    fn a_popup_takes_the_dock_of_the_monitor_its_anchor_is_on() {
        let monitors = [
            monitor(r"\\.\DISPLAY1", 0, 1920),
            monitor(r"\\.\DISPLAY2", 1920, 3840),
        ];
        assert_eq!(monitor_at(&monitors, 100, 10), Some(r"\\.\DISPLAY1"));
        assert_eq!(
            monitor_at(&monitors, 1919, 1079),
            Some(r"\\.\DISPLAY1"),
            "the last pixel"
        );
        assert_eq!(
            monitor_at(&monitors, 1920, 10),
            Some(r"\\.\DISPLAY2"),
            "the right edge is exclusive"
        );
        assert_eq!(monitor_at(&monitors, 3000, 500), Some(r"\\.\DISPLAY2"));
        assert_eq!(
            monitor_at(&monitors, 5000, 10),
            None,
            "off every monitor: the bars' own look"
        );
        assert_eq!(monitor_at(&[], 0, 0), None);
    }

    #[test]
    fn a_fatal_exit_is_an_abnormal_one_for_the_guard() {
        use dbb_taskbar::supervise::{Action, Supervisor};
        assert_ne!(EXIT_FATAL, 0);
        assert_ne!(
            EXIT_FATAL, EXIT_RESTART,
            "a restart request is not counted; a stuck start must be"
        );
        assert!(matches!(
            Supervisor::new().on_exit(0, EXIT_FATAL, 60_000),
            Action::Respawn { counted: true, .. }
        ));
    }
}
