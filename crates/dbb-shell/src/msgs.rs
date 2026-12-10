//! Window messages and timers of the UI. Window procedures never touch the app state: they post one of these to the
//! app window, and only the message loop's turn runs the handler (explorer can send us messages while a
//! `SHAppBarMessage` call of ours waits, so a window procedure must not touch the state). A handler that is
//! dispatched again inside a blocking call is queued by `reentry::Serial`, not dropped.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

pub mod dock_extras;

use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer, WM_APP},
};

mod display;
mod mic;
pub use display::post_confirm;
pub use display::{
    post_display, take_confirms, take_display, wake_event, Confirm, TIMER_DISPLAY_REVERT,
    WM_APP_DISPLAY,
};
pub use mic::{post_mic, take_mic, MIC_HOTKEY_ID, WM_APP_MIC};

/// `uCallbackMessage` of every bar's app-bar registration: explorer sends it to the bar window. `wParam` is the
/// `ABN_*` code, `lParam` the notification's own value (1 = a fullscreen app opened).
pub const WM_APP_ABN: u32 = WM_APP + 1;
/// To the app window from a bar: an `ABN_*` arrived. `wParam` = code | value << 8, `lParam` = the bar's `HWND`.
pub const WM_APP_APPBAR: u32 = WM_APP + 2;
/// Something may have changed the monitors (display change, DPI change, work area): enumerate and diff.
pub const WM_APP_MONITORS: u32 = WM_APP + 3;
/// A fullscreen watcher or `ABN_FULLSCREENAPP` fired: re-evaluate the rule on every monitor.
pub const WM_APP_FULLSCREEN: u32 = WM_APP + 4;
/// Quit the UI normally (console Ctrl+C in `--standalone`, `WM_CLOSE`).
pub const WM_APP_QUIT: u32 = WM_APP + 5;
/// `UISettings` changed (a thread-pool thread posts it).
pub const WM_APP_SYSTEM: u32 = WM_APP + 6;
/// `TaskbarCreated` arrived (explorer restarted and forgot the app bars): register them again on this turn of the loop.
pub const WM_APP_TASKBAR: u32 = WM_APP + 7;
/// Leave with exit code 3 so the guard starts a new UI at once (the dbb menu's "Restart dbb", W11).
pub const WM_APP_RESTART: u32 = WM_APP + 8;
/// The cursor source's trailing check (`dock::follow`): read the cursor and tell the dwell rule.
pub const WM_APP_CURSOR: u32 = WM_APP + 9;
/// Handlers are still waiting (`reentry::Serial` stopped replaying them to let the message loop turn): run the rest.
pub const WM_APP_WAKE: u32 = WM_APP + 10;
/// The dbb menu's "Show Windows taskbar": ask the guard to reveal explorer's taskbar (docs/shell-design.md 3.6).
pub const WM_APP_REVEAL: u32 = WM_APP + 11;
/// The next step of the first layout of the bars (`App::on_boot`): one bar per turn of the message loop.
pub const WM_APP_BOOT: u32 = WM_APP + 12;
/// A refraction source has a frame, or its capture closed (any thread posts it, `post_backdrop`): the glass windows take it.
pub const WM_APP_BACKDROP: u32 = WM_APP + 13;
/// The session was unlocked or a user came back (`WM_WTSSESSION_CHANGE`): a refraction source that failed tries again.
pub const WM_APP_RETRY_REFRACTION: u32 = WM_APP + 14;
/// The default output device's volume, mute or the device list changed (`dbb_win::audio`'s worker posts it): the volume
/// item and an open volume popover read the state again.
pub const WM_APP_AUDIO: u32 = WM_APP + 15;
/// The connectivity, the connection or the Wi-Fi signal (or, while the network popover is open, the list of Wi-Fi networks)
/// changed (`dbb_win::network`'s worker posts it): the network item and an open network popover read the state again.
pub const WM_APP_NETWORK: u32 = WM_APP + 16;
/// The effective power mode changed (`dbb_win::power`'s callback posts it from a system thread): the battery item and an
/// open battery popover read the state again. The level, the power source and the energy saver arrive as
/// `WM_POWERBROADCAST` and need no post.
pub const WM_APP_BATTERY: u32 = WM_APP + 17;
/// The foreground window changed, or moved, hid or showed (the fullscreen watcher's hooks post it): an auto-hiding dock
/// reads the foreground window and judges whether it covers the dock (`dock::dodge`).
pub const WM_APP_FOREGROUND: u32 = WM_APP + 18;
/// The tray host (`crate::tray`) changed what it holds: an icon came, went or changed, or its app died (the host's thread
/// posts it): the chevron on the bars and an open tray popover read the icons again.
pub const WM_APP_TRAY: u32 = WM_APP + 19;
/// The tray host's thread made its window or ended (`tray::host::EV_READY`, `EV_ENDED`): `wParam` = the host's generation,
/// `lParam` = the event. Never coalesced: each one moves the lifecycle on.
pub const WM_APP_TRAY_HOST: u32 = WM_APP + 20;
/// Explorer handled the probe sent after the layout retries ran out (`appbar::probe_explorer`): it answers again. `wParam` =
/// the probe's generation. Never coalesced.
pub const WM_APP_EXPLORER_ANSWERED: u32 = WM_APP + 21;
/// What is playing changed in a way the UI shows (`dbb_win::media`'s worker posts it; also a source name that was resolved, or
/// the user's pick of another player): the bar item and an open media popover read the state again.
pub const WM_APP_MEDIA: u32 = WM_APP + 22;

/// A click on the top bar's Windows glyph or the dock's Start item while `launcher.enabled` (`top_bar::open_start`): the app
/// opens or closes the launcher on that bar's monitor. `wParam` 1 = the monitor's centre is in `lParam` ([`post_launcher_start`]
/// packs it as the reveal does), 0 = the cursor's monitor.
pub const WM_APP_LAUNCHER_START: u32 = WM_APP + 0x17;
/// Sticky Keys was switched on or off (`WM_SETTINGCHANGE` with `SPI_SETSTICKYKEYS`, sent: only a post is safe there): the
/// launcher's Win key gate reads it again (`SwitchState::refresh_sticky`).
pub const WM_APP_STICKY_KEYS: u32 = WM_APP + 0x18;

/// Quiet period after the last `ABN_POSCHANGED` / `SPI_SETWORKAREA` of a burst before one layout runs.
pub const TIMER_RELAYOUT: usize = 1;
pub const RELAYOUT_QUIET_MS: u32 = 100;
/// Hysteresis before bars return to topmost after a fullscreen app left.
pub const TIMER_FULLSCREEN_RESTORE: usize = 2;
/// `--run-secs`: the one-shot that ends a development run.
pub const TIMER_RUN_END: usize = 3;
/// The dock's dwell on another monitor (`dock::follow`).
pub const TIMER_FOLLOW: usize = 4;
/// `--sim-cursor`: the next step of the development cursor script.
pub const TIMER_SIM_CURSOR: usize = 5;
/// The GPU warm-up's deadlines (`glass_window::WARM_SLOW_MS`, then `WARM_FATAL_MS`): a one-shot, killed when the warm-up ends.
pub const TIMER_WARM_DEADLINE: usize = 6;
/// A dock menu waits for the Start menu to leave the foreground (`dock::start_gate::WAIT_MS`): a one-shot, killed when it opens.
pub const TIMER_MENU_START: usize = 8;
/// The second foreground read after a maximise or snap (`post_foreground_settling`): a one-shot.
pub const TIMER_FOREGROUND_SETTLE: usize = 7;
/// The one read of the work area after the first direct app bar `SETPOS` (`appbar::WORK_AREA_CHECK_MS`): a one-shot.
pub const TIMER_WORK_AREA: usize = 9;
/// The end of a media grace (`media::select::GRACE_MS`): the shown session left, or its title went empty. A one-shot, armed
/// only at that moment.
pub const TIMER_MEDIA_GRACE: usize = 10;
/// `--simulate-removal`: removes the glass device once, as a driver reset does (a development run on a secondary monitor).
pub const TIMER_SIM_REMOVAL: usize = 12;
/// A lost GPU device waits for something that posts no message when it lets go (`glass_window::REPLACE_RETRY_MS` after the
/// last look): the replacement is checked again. A one-shot, armed only while a replacement waits.
pub const TIMER_REPLACE_RETRY: usize = 13;
/// The launcher's one deadline (`Launcher::deadline`: the usage history's delayed write): a one-shot, set by
/// `App::arm_launcher_timer` after every call that may move it, killed when nothing waits.
pub const TIMER_LAUNCHER: usize = 14;
/// How long after the shell hook's message the second read is made: the window may not have its final rectangle yet.
pub const FOREGROUND_SETTLE_MS: u32 = 50;

/// Every `WM_APP + n` message of the app window and its bars, by block: this file `1..=0x1A` (room up to `0x27`),
/// `menu` `0x28`, the dock (`dock::wm`) `0x40..=0x4C`, `apps::icons` `0x42`, the top bars, `apps::names` and `apps::tab_title` `0x60..=0x64`,
/// `menus` and `popover` `0x70..=0x73`, the switcher `0x80..=0x81`, the launcher `0x82..=0x83` (`0x82` the Win key machine's
/// command, `0x83` a worker's data; its Start click is `WM_APP_LAUNCHER_START` in this file), the dock extras `0x84..=0x8A`
/// (room up to `0x8F`; `dock_extras`, which has its own tables, chained by the test). A new id is added here and to the test
/// that compares them (it fails when two are equal).
///
/// Not in the list: the popup host's `WM_FRAME = WM_APP + 0x50` (`popup::frame`), the frame clock's message to the **input
/// windows of the popups** (not the app window), so it never reaches `app_proc`. No other window of ours may use `0x50`.
#[cfg(test)]
pub(crate) const APP_MESSAGES: &[(&str, u32)] = &[
    ("WM_APP_ABN", WM_APP_ABN),
    ("WM_APP_APPBAR", WM_APP_APPBAR),
    ("WM_APP_MONITORS", WM_APP_MONITORS),
    ("WM_APP_FULLSCREEN", WM_APP_FULLSCREEN),
    ("WM_APP_QUIT", WM_APP_QUIT),
    ("WM_APP_SYSTEM", WM_APP_SYSTEM),
    ("WM_APP_TASKBAR", WM_APP_TASKBAR),
    ("WM_APP_RESTART", WM_APP_RESTART),
    ("WM_APP_CURSOR", WM_APP_CURSOR),
    ("WM_APP_WAKE", WM_APP_WAKE),
    ("WM_APP_REVEAL", WM_APP_REVEAL),
    ("WM_APP_BOOT", WM_APP_BOOT),
    ("WM_APP_BACKDROP", WM_APP_BACKDROP),
    ("WM_APP_RETRY_REFRACTION", WM_APP_RETRY_REFRACTION),
    ("WM_APP_AUDIO", WM_APP_AUDIO),
    ("WM_APP_NETWORK", WM_APP_NETWORK),
    ("WM_APP_BATTERY", WM_APP_BATTERY),
    ("WM_APP_FOREGROUND", WM_APP_FOREGROUND),
    ("WM_APP_TRAY", WM_APP_TRAY),
    ("WM_APP_TRAY_HOST", WM_APP_TRAY_HOST),
    ("WM_APP_EXPLORER_ANSWERED", WM_APP_EXPLORER_ANSWERED),
    ("WM_APP_MEDIA", WM_APP_MEDIA),
    ("WM_APP_DISPLAY", WM_APP_DISPLAY),
    ("WM_APP_MIC", WM_APP_MIC),
    ("menu::WM_APP_MENU", crate::menu::WM_APP_MENU),
    ("dock::wm::FRAME", crate::dock::wm::FRAME),
    ("dock::wm::APPS", crate::dock::wm::APPS),
    ("dock::wm::LAUNCHED", crate::dock::wm::LAUNCHED),
    ("dock::wm::INPUT", crate::dock::wm::INPUT),
    ("dock::wm::TIMER", crate::dock::wm::TIMER),
    ("dock::wm::TASKBAR", crate::dock::wm::TASKBAR),
    ("dock::wm::TRIGGER", crate::dock::wm::TRIGGER),
    ("dock::wm::AUTOHIDE", crate::dock::wm::AUTOHIDE),
    ("dock::wm::POPUP_CLOSED", crate::dock::wm::POPUP_CLOSED),
    ("dock::wm::PREVIEW", crate::dock::wm::PREVIEW),
    ("dock::wm::PREVIEW_TIMER", crate::dock::wm::PREVIEW_TIMER),
    ("dock::wm::TRIGGER_BUTTON", crate::dock::wm::TRIGGER_BUTTON),
    (
        "apps::icons::WM_APP_ICONS",
        crate::apps::icons::WM_APP_ICONS,
    ),
    (
        "apps::names::WM_APP_NAMES",
        crate::apps::names::WM_APP_NAMES,
    ),
    (
        "apps::tab_title::WM_APP_TAB_TITLE",
        crate::apps::tab_title::WM_APP_TAB_TITLE,
    ),
    ("bars::WM_APP_CLOCK", crate::top_bar::WM_APP_CLOCK),
    ("bars::WM_APP_WALLPAPER", crate::top_bar::WM_APP_WALLPAPER),
    ("bars::WM_APP_TRAY_FRAME", crate::top_bar::WM_APP_TRAY_FRAME),
    ("menus::WM_APP_MENU_OPEN", crate::menus::WM_APP_MENU_OPEN),
    (
        "dock::menus::WM_APP_DOCK_ACTIVATE",
        crate::dock::menus::WM_APP_DOCK_ACTIVATE,
    ),
    (
        "popover::WM_APP_POPOVER_OPEN",
        crate::popover::WM_APP_POPOVER_OPEN,
    ),
    (
        "popover::WM_APP_POPOVER_TIME",
        crate::popover::WM_APP_POPOVER_TIME,
    ),
    ("switcher::WM_APP_SWITCH", crate::switcher::WM_APP_SWITCH),
    (
        "switcher::WM_APP_SWITCH_HOOK",
        crate::switcher::WM_APP_SWITCH_HOOK,
    ),
    (
        "switcher::WM_APP_LAUNCHER",
        crate::switcher::WM_APP_LAUNCHER,
    ),
    (
        "launcher::WM_APP_LAUNCHER_DATA",
        crate::launcher::WM_APP_LAUNCHER_DATA,
    ),
    ("WM_APP_LAUNCHER_START", WM_APP_LAUNCHER_START),
    ("WM_APP_STICKY_KEYS", WM_APP_STICKY_KEYS),
];

/// Every timer id of the app window and the bars' windows (the tray host's and the popups' timers belong to windows of
/// their own). A new id is added here, to the test that compares them.
#[cfg(test)]
pub(crate) const APP_TIMERS: &[(&str, usize)] = &[
    ("TIMER_RELAYOUT", TIMER_RELAYOUT),
    ("TIMER_FULLSCREEN_RESTORE", TIMER_FULLSCREEN_RESTORE),
    ("TIMER_RUN_END", TIMER_RUN_END),
    ("TIMER_FOLLOW", TIMER_FOLLOW),
    ("TIMER_SIM_CURSOR", TIMER_SIM_CURSOR),
    ("TIMER_WARM_DEADLINE", TIMER_WARM_DEADLINE),
    ("TIMER_FOREGROUND_SETTLE", TIMER_FOREGROUND_SETTLE),
    ("TIMER_MENU_START", TIMER_MENU_START),
    ("TIMER_WORK_AREA", TIMER_WORK_AREA),
    ("TIMER_MEDIA_GRACE", TIMER_MEDIA_GRACE),
    ("TIMER_SIM_REMOVAL", TIMER_SIM_REMOVAL),
    ("TIMER_REPLACE_RETRY", TIMER_REPLACE_RETRY),
    ("TIMER_LAUNCHER", TIMER_LAUNCHER),
    ("TIMER_DISPLAY_REVERT", TIMER_DISPLAY_REVERT),
    ("dock::wm::TIMER_STARTING", crate::dock::wm::TIMER_STARTING),
    ("dock::wm::TIMER_AUTOHIDE", crate::dock::wm::TIMER_AUTOHIDE),
    ("dock::wm::TIMER_PREVIEW", crate::dock::wm::TIMER_PREVIEW),
    ("bars::TIMER_CLOCK", crate::top_bar::TIMER_CLOCK),
    ("bars::TIMER_START", crate::top_bar::TIMER_START),
    ("bars::TIMER_WALLPAPER", crate::top_bar::TIMER_WALLPAPER),
    ("bars::TIMER_TRAY_DWELL", crate::top_bar::TIMER_TRAY_DWELL),
    ("appbar::notice::TIMER_POS", crate::appbar::TIMER_POS),
];

static APP_HWND: AtomicIsize = AtomicIsize::new(0);
static MONITORS_PENDING: AtomicBool = AtomicBool::new(false);
static DISPLAY_CHANGED: AtomicBool = AtomicBool::new(false);
static FULLSCREEN_PENDING: AtomicBool = AtomicBool::new(false);
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);
static BACKDROP_PENDING: AtomicBool = AtomicBool::new(false);
static AUDIO_PENDING: AtomicBool = AtomicBool::new(false);
static NETWORK_PENDING: AtomicBool = AtomicBool::new(false);
static BATTERY_PENDING: AtomicBool = AtomicBool::new(false);
static FOREGROUND_PENDING: AtomicBool = AtomicBool::new(false);
static FOREGROUND_SETTLE: AtomicBool = AtomicBool::new(false);
static TRAY_PENDING: AtomicBool = AtomicBool::new(false);
static MEDIA_PENDING: AtomicBool = AtomicBool::new(false);
static RETRY_REFRACTION_PENDING: AtomicBool = AtomicBool::new(false);

/// The app window, for window procedures, hooks and other threads. 0 before it exists and after it is gone.
pub fn set_app_hwnd(h: isize) {
    APP_HWND.store(h, Ordering::Release);
}

pub fn app_hwnd() -> isize {
    APP_HWND.load(Ordering::Acquire)
}

/// Posts `msg` to the app window from any thread (a worker, a window procedure's relay, a hook). `false` when nothing was
/// posted (no app window, or the post failed).
pub fn post(msg: u32, w: usize, l: isize) -> bool {
    let h = app_hwnd();
    // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
    h != 0 && unsafe { PostMessageW(Some(HWND(h as *mut _)), msg, WPARAM(w), LPARAM(l)) }.is_ok()
}

/// Sets (or restarts: a one-shot re-arm) the timer `id` of the app window; nothing without one.
pub fn set_timer(id: usize, ms: u32) {
    let h = app_hwnd();
    if h != 0 {
        // SAFETY: our own window; setting the same id again restarts the timer.
        unsafe { SetTimer(Some(HWND(h as *mut _)), id, ms, None) };
    }
}

/// Kills the timer `id` of the app window; killing one that is not set is an error value only.
pub fn kill_timer(id: usize) {
    let h = app_hwnd();
    if h != 0 {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(HWND(h as *mut _)), id) };
    }
}

/// Posts a message guarded by a one-in-flight `flag`: nothing when one is already queued; a failed post clears the flag
/// again (no handler will ever take it, and no later post would be made).
fn post_once(flag: &AtomicBool, msg: u32) {
    if !flag.swap(true, Ordering::AcqRel) && !post(msg, 0, 0) {
        flag.store(false, Ordering::Release);
    }
}

/// Posts [`WM_APP_MONITORS`] unless one is already queued (a display change arrives once per window).
pub fn post_monitors() {
    post_once(&MONITORS_PENDING, WM_APP_MONITORS);
}

/// `WM_DISPLAYCHANGE` arrived: [`post_monitors`], and the handler is told it was a display change ([`take_display_change`]),
/// not only a scale or work-area change.
pub fn post_display_change() {
    DISPLAY_CHANGED.store(true, Ordering::Release);
    post_monitors();
}

/// `true` once after [`post_display_change`]: a long stall for the system, in which the Alt+Tab hook may have been dropped.
pub fn take_display_change() -> bool {
    DISPLAY_CHANGED.swap(false, Ordering::AcqRel)
}

/// The handler calls this first, so a change during the handler queues the next one.
pub fn take_monitors() {
    MONITORS_PENDING.store(false, Ordering::Release);
}

/// Posts [`WM_APP_FULLSCREEN`] unless one is already queued. Callable from any thread.
pub fn post_fullscreen() {
    post_once(&FULLSCREEN_PENDING, WM_APP_FULLSCREEN);
}

pub fn take_fullscreen() {
    FULLSCREEN_PENDING.store(false, Ordering::Release);
}

/// Posts [`WM_APP_BACKDROP`] unless one is already queued. Callable from any thread (the capture pool's): a source that
/// delivers 280 frames a second still queues one message until the handler runs.
pub fn post_backdrop() {
    post_once(&BACKDROP_PENDING, WM_APP_BACKDROP);
}

/// The handler calls this first, so a frame that arrives during the handler queues the next message.
pub fn take_backdrop() {
    BACKDROP_PENDING.store(false, Ordering::Release);
}

/// Posts [`WM_APP_AUDIO`] unless one is already queued. Callable from any thread (the audio worker's).
pub fn post_audio() {
    post_once(&AUDIO_PENDING, WM_APP_AUDIO);
}

/// The handler calls this first, so a change during the handler queues the next message.
pub fn take_audio() {
    AUDIO_PENDING.store(false, Ordering::Release);
}

/// Posts [`WM_APP_NETWORK`] unless one is already queued. Callable from any thread (the network worker's).
pub fn post_network() {
    post_once(&NETWORK_PENDING, WM_APP_NETWORK);
}

/// The handler calls this first, so a change during the handler queues the next message.
pub fn take_network() {
    NETWORK_PENDING.store(false, Ordering::Release);
}

/// Posts [`WM_APP_BATTERY`] unless one is already queued. Callable from any thread (the power mode callback's).
pub fn post_battery() {
    post_once(&BATTERY_PENDING, WM_APP_BATTERY);
}

/// The handler calls this first, so a change during the handler queues the next message.
pub fn take_battery() {
    BATTERY_PENDING.store(false, Ordering::Release);
}

/// Posts [`WM_APP_TRAY`] unless one is already queued. Callable from any thread (the tray host's).
pub fn post_tray() {
    post_once(&TRAY_PENDING, WM_APP_TRAY);
}

/// The handler calls this first, so a change during the handler queues the next message.
pub fn take_tray() {
    TRAY_PENDING.store(false, Ordering::Release);
}

/// Posts [`WM_APP_MEDIA`] unless one is already queued. Callable from any thread (the media worker's). Counted under
/// `DBB_TRACE` as `media-posts` when it was queued.
pub fn post_media() {
    if !MEDIA_PENDING.swap(true, Ordering::AcqRel) {
        if post(WM_APP_MEDIA, 0, 0) {
            crate::trace::media_post();
        } else {
            MEDIA_PENDING.store(false, Ordering::Release);
        }
    }
}

/// The handler calls this first, so a change during the handler queues the next message.
pub fn take_media() {
    MEDIA_PENDING.store(false, Ordering::Release);
}

/// Posts [`WM_APP_TRAY_HOST`]: host `gen` has `event`. Callable from any thread (the tray host's). `false` when nothing was
/// posted (no app window: the process is ending and waits for the thread itself). A lost event is logged: the UI finds a
/// thread that ended without its `EV_ENDED` at its next `tray::sync` (`JoinHandle::is_finished`).
pub fn post_tray_host(gen: u64, event: u32) -> bool {
    let posted = post(WM_APP_TRAY_HOST, gen as usize, event as isize);
    if !posted {
        log::warn!("tray host {gen}: event {event} could not be posted to the UI");
    }
    posted
}

/// Posts [`WM_APP_FOREGROUND`] unless one is already queued. Callable from any thread (the fullscreen watcher's).
pub fn post_foreground() {
    post_once(&FOREGROUND_PENDING, WM_APP_FOREGROUND);
}

/// The handler calls this first, so a change during the handler queues the next message.
pub fn take_foreground() {
    FOREGROUND_PENDING.store(false, Ordering::Release);
}

/// [`post_foreground`] for a window that was just maximised, snapped or moved to another monitor (the shell hook's
/// `HSHELL_GETMINRECT` and `HSHELL_MONITORCHANGED`): the message may come before the window has its final rectangle, so
/// the handler also reads again [`FOREGROUND_SETTLE_MS`] later ([`take_foreground_settle`]).
pub fn post_foreground_settling() {
    FOREGROUND_SETTLE.store(true, Ordering::Release);
    post_foreground();
}

/// `true` once after [`post_foreground_settling`]: the handler arms the one-shot second read.
pub fn take_foreground_settle() -> bool {
    FOREGROUND_SETTLE.swap(false, Ordering::AcqRel)
}

/// A retry trigger for refraction sources (unlock, console reconnect, a removed capture device). One message is in flight
/// at a time: every source of a removed device asks, and one retry serves them all ([`take_retry_refraction`]).
pub fn post_retry_refraction() {
    post_once(&RETRY_REFRACTION_PENDING, WM_APP_RETRY_REFRACTION);
}

/// The retry handler ran: the next [`post_retry_refraction`] posts again.
pub fn take_retry_refraction() {
    RETRY_REFRACTION_PENDING.store(false, Ordering::Release);
}

pub fn post_appbar(code: u32, value: isize, bar: isize) {
    post(
        WM_APP_APPBAR,
        (code as usize) | ((value as usize & 0xFF) << 8),
        bar,
    );
}

pub fn post_quit() {
    post(WM_APP_QUIT, 0, 0);
}

pub fn post_system() {
    post(WM_APP_SYSTEM, 0, 0);
}

/// The next step of the first layout (see [`WM_APP_BOOT`]).
pub fn post_boot() {
    post(WM_APP_BOOT, 0, 0);
}

/// The probe's callback runs inside the message loop's own calls on this thread: it only posts, the layout runs on a later
/// turn ([`WM_APP_EXPLORER_ANSWERED`]).
pub fn post_explorer_answered(generation: u64) {
    post(WM_APP_EXPLORER_ANSWERED, generation as usize, 0);
}

pub fn post_taskbar_created() {
    post(WM_APP_TASKBAR, 0, 0);
}

/// The dbb menu's "Restart dbb" (W14).
pub fn post_restart() {
    post(WM_APP_RESTART, 0, 0);
}

/// The dbb menu's "Show Windows taskbar" (T4). The point is the centre of the dbb menu's anchor (the bar item it opened
/// from), so its monitor is the top bar's even when the row was picked with the keyboard; without an anchor the cursor
/// stands in. The guard focuses the taskbar of that monitor. `wParam` 1 = the point is in `lParam`.
pub fn post_reveal() {
    match reveal_point(crate::menus::dbb_anchor_point(), dbb_win::input::cursor_pos) {
        Some(p) => post(WM_APP_REVEAL, 1, dbb_taskbar::supervise::pack_point(p)),
        None => post(WM_APP_REVEAL, 0, 0),
    };
}

/// The anchor's centre, else the cursor (only read when there is no anchor).
fn reveal_point(
    anchor: Option<(i32, i32)>,
    cursor: impl FnOnce() -> Option<(i32, i32)>,
) -> Option<(i32, i32)> {
    anchor.or_else(cursor)
}

/// The launcher's Start click (see [`WM_APP_LAUNCHER_START`]): `monitor` is the clicked bar's monitor rectangle, `None` the
/// cursor's monitor. Only a post: the click runs inside a handler that holds the app.
pub fn post_launcher_start(monitor: Option<dbb_win::backdrop::Rect>) -> bool {
    match monitor {
        Some(m) => post(
            WM_APP_LAUNCHER_START,
            1,
            dbb_taskbar::supervise::pack_point(((m.left + m.right) / 2, (m.top + m.bottom) / 2)),
        ),
        None => post(WM_APP_LAUNCHER_START, 0, 0),
    }
}

/// Sticky Keys changed (see [`WM_APP_STICKY_KEYS`]).
pub fn post_sticky_keys() {
    post(WM_APP_STICKY_KEYS, 0, 0);
}

/// The monitor centre of a [`WM_APP_LAUNCHER_START`] (`None`: the cursor's monitor).
pub fn decode_launcher_start(w: usize, l: isize) -> Option<(i32, i32)> {
    decode_reveal(w, l)
}

/// The point of a [`WM_APP_REVEAL`] (`None`: the primary monitor).
pub fn decode_reveal(w: usize, l: isize) -> Option<(i32, i32)> {
    (w == 1).then(|| dbb_taskbar::supervise::unpack_point(l))
}

/// The cursor source's check is due (`dock::follow`).
pub fn post_cursor() {
    post(WM_APP_CURSOR, 0, 0);
}

/// A popup closed (`popup::Host::close`): an auto-hiding dock that its menu held open lets go (`dock::wm::POPUP_CLOSED`).
pub fn post_popup_closed() {
    post(crate::dock::wm::POPUP_CLOSED, 0, 0);
}

/// Handlers are waiting after a bounded replay (see [`WM_APP_WAKE`]). One message at most is in flight (a wake that is
/// already queued runs the rest); `false` when it could not be posted: the next message that arrives runs them.
pub fn post_wake() -> bool {
    if WAKE_PENDING.swap(true, Ordering::AcqRel) {
        return true;
    }
    let posted = post(WM_APP_WAKE, 0, 0);
    if !posted {
        WAKE_PENDING.store(false, Ordering::Release);
    }
    posted
}

/// The wake message's handler calls this first, so a wake needed during the handler is posted again.
pub fn take_wake() {
    WAKE_PENDING.store(false, Ordering::Release);
}

/// Splits the `wParam` of [`WM_APP_APPBAR`] into the `ABN_*` code and its value.
pub fn decode_appbar(w: usize) -> (u32, isize) {
    ((w & 0xFF) as u32, ((w >> 8) & 0xFF) as isize)
}

#[cfg(test)]
mod tests;
