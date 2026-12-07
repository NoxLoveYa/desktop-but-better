//! PURE: how the guard supervises the UI process `dbb-shell.exe` (docs/shell-design.md 3.3 to 3.5, W1). No OS calls;
//! compiles and tests on any OS with a fake clock (plain `now` milliseconds).
//!
//! - [`Supervisor`]: when to respawn the UI after it exited, and when to give up.
//! - [`UiMessageIds`] and [`decode_ui_message`]: the `DBB_*` messages of the guard <-> UI link (3.3).
//! - [`BarSet`]: the UI's app-bar windows, kept so the guard can `ABM_REMOVE` them when the UI dies or hangs.
//! - [`HangGate`]: at most one hang check at a time, and not more often than every few seconds (3.4).

use crate::events::{Event, WM_APP_FOREGROUND, WM_APP_UI_HANG_RESULT, WM_HOTKEY};
use crate::reveal::Point;

/// Registered window message names (`RegisterWindowMessageW`), posted by the UI to the guard's hidden window (3.3).
pub const MSG_APPBAR_ADD: &str = "DBB_APPBAR_ADD";
pub const MSG_APPBAR_DEL: &str = "DBB_APPBAR_DEL";
/// Posted by the UI just before it registers or moves an app bar (`ABM_NEW`, `ABM_SETPOS`, `ABM_REMOVE`): explorer
/// re-lays out and re-shows its taskbar, which the fight breaker must not count (5.6). `wParam` = the bar's HWND.
pub const MSG_APPBAR_CHANGED: &str = "DBB_APPBAR_CHANGED";
pub const MSG_QUIT_ALL: &str = "DBB_QUIT_ALL";
pub const MSG_REVEAL_TASKBAR: &str = "DBB_REVEAL_TASKBAR";
/// Posted by the UI once at least one of its bars is visible (or it has none to show). Until then the guard keeps the
/// Windows taskbar shown (3.7). `wParam` = the HWND of the UI's hidden app window (`App::hwnd`, not a bar; the guard
/// checks its process).
pub const MSG_UI_READY: &str = "DBB_UI_READY";
/// Posted by the UI when it starts or stops hosting the notification area (`top_bar.tray`, docs/shell-design.md 6.5):
/// wParam 1 = it owns a `Shell_TrayWnd` now, 0 = it does not (any more). A UI that dies while it is 1 cannot tell the apps
/// to go back to explorer, so the guard does (`TrayHosting`).
pub const MSG_TRAY_HOSTING: &str = "DBB_TRAY_HOSTING";

/// File name of the UI, looked up next to `dbb.exe`.
pub const SHELL_EXE: &str = "dbb-shell.exe";
/// Class of the UI's hidden main window (`dbb-shell`, `app/mod.rs`): `WM_CLOSE` to it is the UI's clean quit.
pub const SHELL_WINDOW_CLASS: &str = "DesktopButBetter.Shell";

/// The UI's exit code for "restart dbb": respawn at once, not a crash (W1).
pub const EXIT_RESTART: u32 = 3;
/// Delay before the 1st, 2nd and 3rd respawn after abnormal exits inside the window (3.4).
pub const RESPAWN_DELAYS_MS: [u64; 3] = [0, 1_000, 5_000];
/// More than this many abnormal exits inside [`CRASH_WINDOW_MS`] make the guard give up (3.4).
pub const MAX_CRASHES: usize = 3;
pub const CRASH_WINDOW_MS: u64 = 5 * 60 * 1000;
/// A restart request from a UI that lived shorter than this is a crash loop in disguise: it counts as a crash.
pub const MIN_RESTART_UPTIME_MS: u64 = 1_000;
/// More than this many restart requests (exit code 3, uncounted as crashes) inside [`RESTART_WINDOW_MS`] also make the
/// guard give up: a UI that restarts itself in a loop (a GPU that never comes back) must not keep the user without a
/// taskbar. Looser than the crash budget: "Restart dbb" and a driver reset are normal now and then.
pub const MAX_RESTARTS: usize = 10;
pub const RESTART_WINDOW_MS: u64 = 10 * 60 * 1000;

/// What the guard does after the UI process exited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Start the UI again after `delay_ms` (0: now). `counted`: the exit counted as abnormal.
    Respawn { delay_ms: u64, counted: bool },
    /// Too many abnormal exits or restarts: restore the taskbar, stay alive without UI.
    GiveUp(GiveUpWhy),
}

/// Which budget ran out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GiveUpWhy {
    /// More than [`MAX_CRASHES`] abnormal exits in [`CRASH_WINDOW_MS`].
    Crashes,
    /// More than [`MAX_RESTARTS`] restart requests (exit code 3) in [`RESTART_WINDOW_MS`].
    Restarts,
}

/// The respawn policy (3.4): the n-th abnormal exit in the last 5 minutes respawns after 0 s, 1 s, 5 s; the 4th gives
/// up. Exit code 3 respawns at once and is not counted as a crash, but it has a looser budget of its own
/// ([`MAX_RESTARTS`] in [`RESTART_WINDOW_MS`]). Old exits fall out of the window, so a UI that ran fine for 5 minutes
/// starts the sequence again from 0 s.
#[derive(Debug, Default)]
pub struct Supervisor {
    crashes: Vec<u64>,
    restarts: Vec<u64>,
}

impl Supervisor {
    pub fn new() -> Self {
        Self::default()
    }

    /// The UI process ended at `now` with `exit_code` after running `ran_ms`.
    pub fn on_exit(&mut self, now: u64, exit_code: u32, ran_ms: u64) -> Action {
        if exit_code == EXIT_RESTART && ran_ms >= MIN_RESTART_UPTIME_MS {
            self.restarts
                .retain(|t| now.saturating_sub(*t) < RESTART_WINDOW_MS);
            self.restarts.push(now);
            return if self.restarts.len() > MAX_RESTARTS {
                Action::GiveUp(GiveUpWhy::Restarts)
            } else {
                Action::Respawn {
                    delay_ms: 0,
                    counted: false,
                }
            };
        }
        self.crashes
            .retain(|t| now.saturating_sub(*t) < CRASH_WINDOW_MS);
        self.crashes.push(now);
        match self.crashes.len() {
            n if n > MAX_CRASHES => Action::GiveUp(GiveUpWhy::Crashes),
            n => Action::Respawn {
                delay_ms: RESPAWN_DELAYS_MS[n - 1],
                counted: true,
            },
        }
    }

    /// Abnormal exits currently inside the window.
    pub fn crashes_in_window(&self) -> usize {
        self.crashes.len()
    }
}

/// The ids returned by `RegisterWindowMessageW` for the names above. 0 = registration failed: never matches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UiMessageIds {
    pub appbar_add: u32,
    pub appbar_del: u32,
    pub appbar_changed: u32,
    pub quit_all: u32,
    pub reveal_taskbar: u32,
    pub ui_ready: u32,
    pub tray_hosting: u32,
}

/// `wParam` of `DBB_REVEAL_TASKBAR` for "show, and focus the taskbar on the monitor of the point in `lParam`". 1 is
/// "show, focus the primary taskbar" (the first version of the message); 0 is "hide again".
pub const REVEAL_ON_POINT: usize = 2;

/// A screen point (physical pixels) in an `lParam`: `x` in the low 32 bits, `y` in the high 32 bits.
pub fn pack_point((x, y): Point) -> isize {
    (i64::from(y) << 32 | i64::from(x as u32)) as isize
}

/// The inverse of [`pack_point`].
pub fn unpack_point(l: isize) -> Point {
    (l as i64 as i32, (l as i64 >> 32) as i32)
}

/// `wParam` of `WM_SETTINGCHANGE` when the work area changed.
pub const SPI_SETWORKAREA: usize = 0x2F;

/// `wParam` of `WM_HOTKEY` for the guard's one hotkey (Ctrl+Shift+Win+F5, 3.4).
pub const HOTKEY_ID: usize = 0xDB05;

/// A message for the guard from the UI, a worker thread or the hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiMsg {
    /// `DBB_APPBAR_ADD`: `wParam` = HWND of a bar registered with `ABM_NEW`.
    AppBarAdd(isize),
    /// `DBB_APPBAR_DEL`: `wParam` = HWND.
    AppBarDel(isize),
    /// `DBB_APPBAR_CHANGED`: `wParam` = HWND of a bar the UI is about to register, move or remove.
    AppBarChanged(isize),
    /// Not a message of the UI: `WM_SETTINGCHANGE` with `SPI_SETWORKAREA`, which explorer broadcasts after every
    /// reservation change. Made by the window procedure, never decoded.
    WorkAreaChanged,
    /// `DBB_QUIT_ALL`: restore, stop the UI, exit.
    QuitAll,
    /// `DBB_REVEAL_TASKBAR` (T4, 3.6): `wParam` 0 = hide it again, 1 = show the Windows taskbar (the primary one gets
    /// the focus), [`REVEAL_ON_POINT`] = show it and focus the taskbar on the monitor of the point in `lParam`
    /// ([`pack_point`]).
    RevealTaskbar { on: bool, point: Option<Point> },
    /// `DBB_UI_READY`: `wParam` = HWND of the UI's hidden app window (not a bar); the UI shows something now, so the
    /// Windows taskbar may go.
    UiReady(isize),
    /// Not a message of the UI: the foreground hook (installed only during a reveal) saw this window take the
    /// foreground. Posted by the hook callback, so it never touches the guard's state itself.
    Foreground(isize),
    /// The hang check worker finished: the UI process `pid` did (`hung`) or did not answer `WM_NULL`.
    HangResult { pid: u32, hung: bool },
    /// Ctrl+Shift+Win+F5: restart the UI now.
    Hotkey,
    /// `DBB_TRAY_HOSTING`: `wParam` 1 = the UI hosts the notification area, 0 = it does not.
    TrayHosting(bool),
}

/// Turns a window message into a [`UiMsg`]; `None` means "not ours".
pub fn decode_ui_message(
    ids: UiMessageIds,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> Option<UiMsg> {
    let is = |id: u32| id != 0 && msg == id;
    if is(ids.appbar_add) {
        Some(UiMsg::AppBarAdd(wparam as isize))
    } else if is(ids.appbar_del) {
        Some(UiMsg::AppBarDel(wparam as isize))
    } else if is(ids.appbar_changed) {
        Some(UiMsg::AppBarChanged(wparam as isize))
    } else if is(ids.quit_all) {
        Some(UiMsg::QuitAll)
    } else if is(ids.reveal_taskbar) {
        let point = (wparam == REVEAL_ON_POINT).then(|| unpack_point(lparam));
        Some(UiMsg::RevealTaskbar {
            on: wparam != 0,
            point,
        })
    } else if is(ids.ui_ready) {
        Some(UiMsg::UiReady(wparam as isize))
    } else if is(ids.tray_hosting) {
        Some(UiMsg::TrayHosting(wparam != 0))
    } else if msg == WM_APP_FOREGROUND {
        Some(UiMsg::Foreground(wparam as isize))
    } else if msg == WM_APP_UI_HANG_RESULT {
        Some(UiMsg::HangResult {
            pid: wparam as u32,
            hung: lparam != 0,
        })
    } else if msg == WM_HOTKEY && wparam == HOTKEY_ID {
        Some(UiMsg::Hotkey)
    } else {
        None
    }
}

/// Whether the UI hosts the notification area, as it last said (`DBB_TRAY_HOSTING`). When the UI process ends with it on,
/// the apps' icons are in a table that died with it, and explorer's tray may have missed some: the guard broadcasts
/// `TaskbarCreated` once ([`on_ui_exit`](Self::on_ui_exit)) so every app adds its icons to explorer again.
#[derive(Debug, Default)]
pub struct TrayHosting {
    on: bool,
}

impl TrayHosting {
    pub fn set(&mut self, on: bool) {
        self.on = on;
    }

    /// The UI process ended: whether to broadcast. The flag is cleared, so a respawned UI starts from "off"; it says
    /// "on" again when it hosts again.
    pub fn on_ui_exit(&mut self) -> bool {
        std::mem::take(&mut self.on)
    }
}

/// `DBB_APPBAR_ADD` is accepted only for a window of the UI child (3.3): `window_pid` is
/// `GetWindowThreadProcessId` of the HWND, `ui_pid` the child the guard started (`None`: no UI running).
pub fn accept_bar(hwnd: isize, window_pid: u32, ui_pid: Option<u32>) -> bool {
    hwnd != 0 && window_pid != 0 && ui_pid == Some(window_pid)
}

/// More bars than this are not a real UI (a few per monitor): the list stays bounded.
const MAX_BARS: usize = 64;

/// The UI's registered app-bar windows (3.3), no duplicates.
#[derive(Debug, Default)]
pub struct BarSet {
    bars: Vec<isize>,
}

impl BarSet {
    pub fn add(&mut self, hwnd: isize) -> bool {
        if hwnd == 0 || self.bars.contains(&hwnd) {
            return true;
        }
        if self.bars.len() >= MAX_BARS {
            return false;
        }
        self.bars.push(hwnd);
        true
    }

    pub fn remove(&mut self, hwnd: isize) {
        self.bars.retain(|h| *h != hwnd);
    }

    /// Empties the set and returns what it held (the UI died: remove them all).
    pub fn take_all(&mut self) -> Vec<isize> {
        std::mem::take(&mut self.bars)
    }

    /// A window of the UI to ask for a sign of life (the hang check); `None` while no bar is registered.
    pub fn first(&self) -> Option<isize> {
        self.bars.first().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.bars.is_empty()
    }
}

/// A UI that was started has this long to show its first bar (`DBB_UI_READY`) before the guard terminates it (3.7). The
/// UI gives up on its own earlier (60 s, `dbb-shell`'s `WARM_FATAL_MS`); this is the backstop for one that cannot, a
/// thread stuck in a driver call. A cold GPU driver cache was measured at 17.5 s.
pub const UI_READY_TIMEOUT_MS: u64 = 90_000;

/// Whether the guard waits for the UI to show something before it hides the Windows taskbar (3.7). The taskbar is the
/// user's only taskbar until a dbb bar is visible, so hide sweeps are paused meanwhile: a slow GPU start, a UI that
/// crashed and waits for its respawn, or one that never shows anything all leave the Windows taskbar usable.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum UiWait {
    /// No UI (guard only), or it said it is ready: the guard hides.
    #[default]
    Off,
    /// The UI exited, or its start did not show anything in time: no UI runs, or it is being terminated.
    Down,
    /// The UI process started at `deadline - UI_READY_TIMEOUT_MS` and has not shown a bar yet.
    Starting { deadline: u64 },
}

impl UiWait {
    /// The UI process started at `now`.
    pub fn started(&mut self, now: u64) {
        *self = Self::Starting {
            deadline: now.saturating_add(UI_READY_TIMEOUT_MS),
        };
    }

    /// The machine woke up at `now`. `GetTickCount64` counts the time asleep, so a sleep during the UI's start would end
    /// the 90 s at the resume and kill a healthy UI: the wait starts over. Nothing changes without a UI that is starting.
    pub fn resumed(&mut self, now: u64) {
        if matches!(self, Self::Starting { .. }) {
            self.started(now);
        }
    }

    /// The UI process is gone (exit, crash, kill): the taskbar is needed until the next one shows a bar.
    pub fn down(&mut self) {
        *self = Self::Down;
    }

    /// `DBB_UI_READY`: `true` when a started UI was awaited (the guard may hide now). Without a running, unready UI it
    /// changes nothing (a late message of a UI that is being terminated).
    pub fn ready(&mut self) -> bool {
        if matches!(self, Self::Starting { .. }) {
            *self = Self::Off;
            return true;
        }
        false
    }

    /// Hide sweeps are paused.
    pub fn is_waiting(&self) -> bool {
        !matches!(self, Self::Off)
    }

    /// When the UI must have shown a bar by; `None` without a running, unready UI.
    pub fn deadline(&self) -> Option<u64> {
        match self {
            Self::Starting { deadline } => Some(*deadline),
            _ => None,
        }
    }

    /// `true` once, when the deadline passed: terminate the UI (its exit makes the respawn policy decide).
    pub fn expire(&mut self, now: u64) -> bool {
        match *self {
            Self::Starting { deadline } if now >= deadline => {
                *self = Self::Down;
                true
            }
            _ => false,
        }
    }
}

/// Minimum time between two hang checks. User-intent events come in bursts (a taskbar re-show fires several).
pub const HANG_CHECK_MIN_INTERVAL_MS: u64 = 5_000;
/// `SendMessageTimeoutW` timeout of the hang check (3.4).
pub const HANG_CHECK_TIMEOUT_MS: u32 = 2_000;

/// The events that wake the guard on user intent (3.4): the hang check runs on these and on nothing else.
pub fn is_intent_event(ev: Event) -> bool {
    matches!(
        ev,
        Event::Show | Event::TaskbarCreated | Event::Resume | Event::DisplayChange
    )
}

/// One hang check at a time, at most one per [`HANG_CHECK_MIN_INTERVAL_MS`].
#[derive(Debug, Default)]
pub struct HangGate {
    in_flight: bool,
    last_start: Option<u64>,
}

impl HangGate {
    /// `true`: start a check now (the caller must call [`HangGate::finish`] when it ends).
    pub fn try_begin(&mut self, now: u64) -> bool {
        if self.in_flight
            || self
                .last_start
                .is_some_and(|t| now.saturating_sub(t) < HANG_CHECK_MIN_INTERVAL_MS)
        {
            return false;
        }
        self.in_flight = true;
        self.last_start = Some(now);
        true
    }

    pub fn finish(&mut self) {
        self.in_flight = false;
    }

    /// A new UI process: the old one's check no longer matters, and the new one is not suspect yet.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests;
