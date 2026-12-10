//! The UI process: the app window, the message loop with its wait set, and the bars (docs/shell-design.md 3, 4).
//!
//! One thread owns everything. The wait set is `[settings folder handle, guard process handle, ...]` plus the thread's
//! message queue (`MsgWaitForMultipleObjectsEx`): the thread sleeps in the kernel until one of them has something.
//! The only timers are one-shot: the 100 ms quiet period after a burst of app-bar notifications, the fullscreen
//! hysteresis (`fullscreen::RESTORE_DELAY_MS`) and the launcher's deadline (`launch`). The folder of an open stack popover
//! joins the wait set while it is open (`extras`).
//!
//! Window procedures and other threads never touch [`App`]: they post a `msgs::WM_APP_*` message (explorer may send
//! us messages while one of our `SHAppBarMessage` calls waits, so a handler cannot be re-entered from a procedure).
//!
//! Handlers still go through [`Serial`]: a blocking call inside one (COM, a sent message) can dispatch our window
//! procedure again, and the message then waits and runs when the handler returns, in order. It is never dropped.

mod admin;
mod bars_anim;
mod boot;
mod cursor;
mod display;
mod extras;
mod launch;
mod layout;
mod look;
mod popovers;
mod proc;
mod run;
mod shell;
mod status;
mod summon;
mod switch;

pub use run::run;

use dbb_config::Settings;
use dbb_win::comp::{CompHost, SystemWatch};
use proc::app_proc;
use std::collections::HashMap;
use std::sync::atomic::AtomicU32;
use std::sync::Mutex;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, RegisterClassExW, SetTimer, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_POPUP,
};

use crate::appbar::RelayoutBackoff;
use crate::apps::Tracker;
use crate::backdrop_timer::OneShot;
use crate::bar::render;
use crate::bar::window::BarWindow;
use crate::dock::follow::Follow;
use crate::dock::DockUi;
use crate::fullscreen::{FullscreenState, Watchers};
use crate::guard::GuardLink;
use crate::monitors::{self, MonitorDesc};
use crate::msgs::{self, *};
use crate::reentry::{Serial, Tag};
use crate::refraction_triggers::Triggers;
use crate::settings_watch::SettingsWatch;
use crate::top_bar;

/// The UI's exit code for "I cannot start": the guard counts a crash (`supervise::Supervisor`).
const EXIT_FATAL: u32 = 1;

const CLASS_NAME: PCWSTR = w!("DesktopButBetter.Shell");
/// `SPI_SETWORKAREA`, the `wParam` of the `WM_SETTINGCHANGE` that follows every reservation change.
const SPI_SETWORKAREA: usize = 0x2F;
/// `SPI_SETHIGHCONTRAST`: high contrast was switched; the glass becomes an opaque panel (or back).
const SPI_SETHIGHCONTRAST: usize = 0x43;
/// `SPI_SETDESKWALLPAPER`: the wallpaper changed (also sent for each step of a slideshow).
const SPI_SETDESKWALLPAPER: usize = 0x14;
/// `SPI_SETSTICKYKEYS`: Sticky Keys was switched on or off; the launcher's Win key gate reads it again.
const SPI_SETSTICKYKEYS: usize = 0x3B;
/// `SPI_SETTHREADLOCALINPUTSETTINGS`: "a different input method for each app window" was switched; the keyboard list's
/// `per_window` mode is read again (`docs/status-items-extra.md` 4.2).
const SPI_SETTHREADLOCALINPUTSETTINGS: usize = 0x104F;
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
    /// `--simulate-removal`: remove the glass device once after this many seconds (the recovery's live check).
    pub simulate_removal: Option<u32>,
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
    Microphone,
    Network,
    Battery,
    Tray,
    Media,
    Display,
    Keyboard,
    Bluetooth,
    Stats,
}

impl DevPopover {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "calendar" => Some(Self::Calendar),
            "about" => Some(Self::About),
            "volume" => Some(Self::Volume),
            "microphone" => Some(Self::Microphone),
            "network" => Some(Self::Network),
            "battery" => Some(Self::Battery),
            "tray" => Some(Self::Tray),
            "media" => Some(Self::Media),
            "display" => Some(Self::Display),
            "keyboard" => Some(Self::Keyboard),
            "bluetooth" => Some(Self::Bluetooth),
            "stats" => Some(Self::Stats),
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
    /// The hot corner windows (`extras`).
    corners: crate::corners::Corners,
    fullscreen: HashMap<String, FullscreenState>,
    /// The bars' motion when a summon brings them over a fullscreen app or ends (`bars_anim`).
    bars_anim: bars_anim::BarsAnim,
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
    /// The Alt+Tab switcher: its hook thread, the facts that decide the hook and the cards' icons (`switch`).
    switch: switch::SwitchState,
    /// The Start launcher's data, workers and panel (`launch` is the wiring).
    launcher: crate::launcher::Launcher,
    /// The monitor the panel is on (where it opened, then where it followed the cursor), for the footer's "Windows Start"
    /// (`AppRequest::WindowsStart`) and a refused restart that opens it again.
    launcher_monitor: Option<crate::bar::Rect>,
    /// The monitor the open panel was last told the cursor is on (`summon`): it is told again only when that changes.
    follow_sent: Option<crate::bar::Rect>,
    /// What the last judging with the panel open found, as it was logged (`summon::note_panel_judging`): the next line is
    /// written only when it changes. Empty while the panel is closed.
    summon_note: String,
    /// The last judging found a monitor whose fullscreen app is in front without the foreground: the mouse hook is kept
    /// for it. A transient focus reading leaves this as it was (`summon::watching`).
    watching: bool,
    /// `quit` ran: the UI is ending, so a launcher message still in the queue opens nothing (`launch`).
    quitting: bool,
    /// What the keyboard layout, Bluetooth and stats items know that is not in a setting (`status`).
    status: status::StatusState,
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

/// `WM_SETTINGCHANGE` with `lParam` = `name`: "intl" is a regional setting the user changed (date and time formats),
/// "Environment" is a change of the user's or the system's environment variables (PATH among them).
fn setting_is(lp: LPARAM, name: &str) -> bool {
    let p = lp.0 as *const u16;
    if p.is_null() {
        return false;
    }
    // Compared in place, no copy. `name` has no NUL, so the first unit that differs ends the walk at the latest at the
    // string's own NUL: a shorter string is never read past its end, a longer one one unit past `name`.
    let mut i = 0;
    for want in name.encode_utf16() {
        // SAFETY: for `WM_SETTINGCHANGE` a non-null `lParam` is a NUL-terminated string; every unit read so far matched a
        // non-NUL unit of `name`, so unit `i` is within the string.
        if unsafe { p.add(i).read() } != want {
            return false;
        }
        i += 1;
    }
    // SAFETY: as above; all of `name` matched, so the next unit is at most the string's NUL.
    unsafe { p.add(i).read() == 0 }
}

/// The clock needs its text and timer made again (posted: the sender may be explorer in the middle of our call).
fn post_clock() {
    msgs::post(top_bar::WM_APP_CLOCK, 0, 0);
}

/// The top bars read the wallpaper again (posted: the sender may be explorer in the middle of our call).
fn post_wallpaper_changed() {
    msgs::post(top_bar::WM_APP_WALLPAPER, top_bar::WALLPAPER_CHANGED, 0);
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

#[cfg(test)]
mod tests;
