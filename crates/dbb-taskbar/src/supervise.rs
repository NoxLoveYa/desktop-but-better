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

/// The UI's exit code for "restart dbb": respawn at once, not a crash (W1).
pub const EXIT_RESTART: u32 = 3;
/// Delay before the 1st, 2nd and 3rd respawn after abnormal exits inside the window (3.4).
pub const RESPAWN_DELAYS_MS: [u64; 3] = [0, 1_000, 5_000];
/// More than this many abnormal exits inside [`CRASH_WINDOW_MS`] make the guard give up (3.4).
pub const MAX_CRASHES: usize = 3;
pub const CRASH_WINDOW_MS: u64 = 5 * 60 * 1000;
/// A restart request from a UI that lived shorter than this is a crash loop in disguise: it counts as a crash.
pub const MIN_RESTART_UPTIME_MS: u64 = 1_000;

/// What the guard does after the UI process exited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Start the UI again after `delay_ms` (0: now). `counted`: the exit counted as abnormal.
    Respawn { delay_ms: u64, counted: bool },
    /// Too many abnormal exits: restore the taskbar, stay alive without UI.
    GiveUp,
}

/// The respawn policy (3.4): the n-th abnormal exit in the last 5 minutes respawns after 0 s, 1 s, 5 s; the 4th gives
/// up. Exit code 3 respawns at once and is not counted. Old exits fall out of the window, so a UI that ran fine for
/// 5 minutes starts the sequence again from 0 s.
#[derive(Debug, Default)]
pub struct Supervisor {
    crashes: Vec<u64>,
}

impl Supervisor {
    pub fn new() -> Self {
        Self::default()
    }

    /// The UI process ended at `now` with `exit_code` after running `ran_ms`.
    pub fn on_exit(&mut self, now: u64, exit_code: u32, ran_ms: u64) -> Action {
        if exit_code == EXIT_RESTART && ran_ms >= MIN_RESTART_UPTIME_MS {
            return Action::Respawn {
                delay_ms: 0,
                counted: false,
            };
        }
        self.crashes
            .retain(|t| now.saturating_sub(*t) < CRASH_WINDOW_MS);
        self.crashes.push(now);
        match self.crashes.len() {
            n if n > MAX_CRASHES => Action::GiveUp,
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
mod tests {
    use super::*;

    const IDS: UiMessageIds = UiMessageIds {
        appbar_add: 0xC001,
        appbar_del: 0xC002,
        quit_all: 0xC003,
        reveal_taskbar: 0xC004,
        appbar_changed: 0xC005,
        ui_ready: 0xC006,
        tray_hosting: 0xC007,
    };

    fn respawn(delay_ms: u64) -> Action {
        Action::Respawn {
            delay_ms,
            counted: true,
        }
    }

    #[test]
    fn a_ui_that_dies_while_it_hosts_the_tray_gets_one_broadcast() {
        let mut t = TrayHosting::default();
        assert!(!t.on_ui_exit(), "never hosted: nothing to undo");
        t.set(true);
        assert!(t.on_ui_exit(), "the UI died with the host window");
        assert!(!t.on_ui_exit(), "once: a respawned UI starts from off");
        // The UI turned it off (and broadcast itself) before it left: nothing for the guard to do.
        t.set(true);
        t.set(false);
        assert!(!t.on_ui_exit());
    }

    #[test]
    fn abnormal_exits_respawn_after_0_1_and_5_seconds() {
        let mut s = Supervisor::new();
        assert_eq!(s.on_exit(10_000, 1, 60_000), respawn(0));
        assert_eq!(s.on_exit(20_000, 0xC000_0005, 5_000), respawn(1_000));
        assert_eq!(s.on_exit(30_000, 1, 5_000), respawn(5_000));
    }

    #[test]
    fn the_fourth_abnormal_exit_in_five_minutes_gives_up() {
        let mut s = Supervisor::new();
        for t in [0, 10_000, 20_000] {
            assert!(matches!(
                s.on_exit(t, 1, 5_000),
                Action::Respawn { counted: true, .. }
            ));
        }
        assert_eq!(s.on_exit(30_000, 1, 5_000), Action::GiveUp);
        assert_eq!(s.on_exit(31_000, 1, 5_000), Action::GiveUp); // stays given up while the window is full
    }

    #[test]
    fn exits_older_than_five_minutes_fall_out_of_the_window() {
        let mut s = Supervisor::new();
        s.on_exit(0, 1, 5_000);
        s.on_exit(1_000, 1, 5_000);
        s.on_exit(2_000, 1, 5_000);
        // 5 minutes after the first exit it is out of the window (exactly at the edge too): 3 are in, so a respawn.
        assert_eq!(s.on_exit(CRASH_WINDOW_MS, 1, 5_000), respawn(5_000));
        assert_eq!(s.crashes_in_window(), 3);
        // Much later everything has expired: the sequence starts again at 0 s.
        assert_eq!(s.on_exit(CRASH_WINDOW_MS * 10, 1, 5_000), respawn(0));
        assert_eq!(s.crashes_in_window(), 1);
    }

    #[test]
    fn a_clock_that_stands_still_counts_every_exit() {
        let mut s = Supervisor::new();
        assert_eq!(s.on_exit(500, 1, 0), respawn(0));
        assert_eq!(s.on_exit(500, 1, 0), respawn(1_000));
        assert_eq!(s.on_exit(500, 1, 0), respawn(5_000));
        assert_eq!(s.on_exit(500, 1, 0), Action::GiveUp);
    }

    #[test]
    fn a_restart_request_respawns_at_once_and_is_not_counted() {
        let mut s = Supervisor::new();
        for i in 0..20 {
            assert_eq!(
                s.on_exit(i * 10_000, EXIT_RESTART, 60_000),
                Action::Respawn {
                    delay_ms: 0,
                    counted: false
                }
            );
        }
        assert_eq!(s.crashes_in_window(), 0);
        // It does not reset the crashes already counted either.
        s.on_exit(1, 1, 5_000);
        s.on_exit(2, EXIT_RESTART, 60_000);
        assert_eq!(s.on_exit(3, 1, 5_000), respawn(1_000));
    }

    #[test]
    fn a_restart_request_from_a_ui_that_just_started_counts_as_a_crash() {
        let mut s = Supervisor::new();
        assert_eq!(s.on_exit(0, EXIT_RESTART, 10), respawn(0));
        assert_eq!(s.on_exit(1, EXIT_RESTART, 10), respawn(1_000));
        assert_eq!(s.on_exit(2, EXIT_RESTART, 10), respawn(5_000));
        assert_eq!(s.on_exit(3, EXIT_RESTART, 10), Action::GiveUp);
        // Exactly at the minimum uptime it is a real restart request.
        let mut s = Supervisor::new();
        assert_eq!(
            s.on_exit(0, EXIT_RESTART, MIN_RESTART_UPTIME_MS),
            Action::Respawn {
                delay_ms: 0,
                counted: false
            }
        );
        assert_eq!(
            s.on_exit(0, EXIT_RESTART, MIN_RESTART_UPTIME_MS - 1),
            respawn(0)
        );
    }

    #[test]
    fn a_clean_exit_without_a_quit_request_is_abnormal() {
        // `DBB_QUIT_ALL` ends the guard before the exit is looked at, so code 0 here means the UI left on its own.
        let mut s = Supervisor::new();
        assert_eq!(s.on_exit(0, 0, 60_000), respawn(0));
    }

    #[test]
    fn the_four_registered_messages_decode_with_their_arguments() {
        assert_eq!(
            decode_ui_message(IDS, 0xC001, 0x1234, 0),
            Some(UiMsg::AppBarAdd(0x1234))
        );
        assert_eq!(
            decode_ui_message(IDS, 0xC002, 0x1234, 0),
            Some(UiMsg::AppBarDel(0x1234))
        );
        assert_eq!(decode_ui_message(IDS, 0xC003, 0, 0), Some(UiMsg::QuitAll));
        assert_eq!(
            decode_ui_message(IDS, 0xC004, 1, 0),
            Some(UiMsg::RevealTaskbar {
                on: true,
                point: None
            })
        );
        assert_eq!(
            decode_ui_message(IDS, 0xC004, 0, 0),
            Some(UiMsg::RevealTaskbar {
                on: false,
                point: None
            })
        );
        // wParam 1 ignores lParam (the old message); wParam 2 carries the monitor point.
        assert_eq!(
            decode_ui_message(IDS, 0xC004, 1, 77),
            Some(UiMsg::RevealTaskbar {
                on: true,
                point: None
            })
        );
        let l = pack_point((2_500, -40));
        assert_eq!(
            decode_ui_message(IDS, 0xC004, REVEAL_ON_POINT, l),
            Some(UiMsg::RevealTaskbar {
                on: true,
                point: Some((2_500, -40))
            })
        );
        assert_eq!(
            decode_ui_message(IDS, 0xC004, REVEAL_ON_POINT, 0),
            Some(UiMsg::RevealTaskbar {
                on: true,
                point: Some((0, 0))
            })
        );
        // A wParam the message does not define still means "show", on the primary taskbar.
        assert_eq!(
            decode_ui_message(IDS, 0xC004, 9, l),
            Some(UiMsg::RevealTaskbar {
                on: true,
                point: None
            })
        );
        assert_eq!(
            decode_ui_message(IDS, WM_APP_FOREGROUND, 0x1234, 0),
            Some(UiMsg::Foreground(0x1234))
        );
        assert_eq!(
            decode_ui_message(IDS, 0xC005, 0x1234, 0),
            Some(UiMsg::AppBarChanged(0x1234))
        );
        assert_eq!(
            decode_ui_message(IDS, 0xC006, 0x1234, 0),
            Some(UiMsg::UiReady(0x1234))
        );
        assert_eq!(
            decode_ui_message(IDS, 0xC007, 1, 0),
            Some(UiMsg::TrayHosting(true))
        );
        assert_eq!(
            decode_ui_message(IDS, 0xC007, 0, 0),
            Some(UiMsg::TrayHosting(false))
        );
        assert_eq!(decode_ui_message(IDS, 0xC008, 1, 0), None);
        assert_eq!(decode_ui_message(IDS, 0x0001, 1, 0), None);
    }

    #[test]
    fn a_started_ui_is_awaited_until_it_says_ready() {
        let mut w = UiWait::default();
        assert!(
            !w.is_waiting(),
            "no UI (guard only): the guard hides at once"
        );
        assert!(!w.ready());
        w.started(1_000);
        assert!(w.is_waiting());
        assert_eq!(w.deadline(), Some(1_000 + UI_READY_TIMEOUT_MS));
        assert!(w.ready());
        assert!(!w.is_waiting());
        assert_eq!(w.deadline(), None);
        assert!(!w.ready(), "a second message changes nothing");
    }

    #[test]
    fn a_ui_that_is_gone_is_awaited_without_a_deadline_and_its_late_message_is_ignored() {
        let mut w = UiWait::default();
        w.started(0);
        w.down();
        assert!(w.is_waiting());
        assert_eq!(w.deadline(), None);
        assert!(
            !w.ready(),
            "no UI runs: a message in flight from the dead one does not end the wait"
        );
        assert!(w.is_waiting());
        w.started(5_000);
        assert!(w.ready(), "the next UI ends it");
    }

    #[test]
    fn a_sleep_during_the_start_does_not_count_against_the_ui() {
        let mut w = UiWait::default();
        w.resumed(5_000);
        assert!(!w.is_waiting(), "no UI: nothing to restart");
        w.started(1_000);
        // Slept from 2 s to 600 s: without the restart the deadline (91 s) would have passed.
        w.resumed(600_000);
        assert_eq!(w.deadline(), Some(600_000 + UI_READY_TIMEOUT_MS));
        assert!(!w.expire(600_000 + UI_READY_TIMEOUT_MS - 1));
        // A UI that is down or ready is not touched.
        let mut down = UiWait::default();
        down.started(0);
        down.down();
        down.resumed(10);
        assert_eq!(down.deadline(), None);
        let mut ready = UiWait::default();
        ready.started(0);
        ready.ready();
        ready.resumed(10);
        assert!(!ready.is_waiting());
    }

    #[test]
    fn a_ui_that_never_shows_a_bar_expires_once() {
        let mut w = UiWait::default();
        w.started(100);
        assert!(!w.expire(100 + UI_READY_TIMEOUT_MS - 1));
        assert!(w.expire(100 + UI_READY_TIMEOUT_MS));
        assert!(
            w.is_waiting(),
            "the taskbar stays until a UI shows something"
        );
        assert!(!w.expire(u64::MAX), "once");
        assert_eq!(w.deadline(), None);
        // A UI that was ready is never terminated by this.
        let mut w = UiWait::default();
        w.started(0);
        w.ready();
        assert!(!w.expire(u64::MAX));
    }

    #[test]
    fn a_screen_point_round_trips_through_an_lparam() {
        for p in [
            (0, 0),
            (1, 1),
            (-1, -1),
            (2_560, 1_440),
            (-1_920, 300),
            (-3, 4_000),
            (i32::MAX, i32::MIN),
            (i32::MIN, i32::MAX),
        ] {
            assert_eq!(unpack_point(pack_point(p)), p, "{p:?}");
        }
    }

    #[test]
    fn a_failed_registration_never_matches() {
        let none = UiMessageIds::default();
        assert_eq!(decode_ui_message(none, 0, 5, 0), None); // WM_NULL
        let partial = UiMessageIds {
            quit_all: 0xC003,
            ..UiMessageIds::default()
        };
        assert_eq!(decode_ui_message(partial, 0, 5, 0), None);
        assert_eq!(
            decode_ui_message(partial, 0xC003, 0, 0),
            Some(UiMsg::QuitAll)
        );
    }

    #[test]
    fn hang_result_and_hotkey_decode() {
        assert_eq!(
            decode_ui_message(IDS, WM_APP_UI_HANG_RESULT, 77, 1),
            Some(UiMsg::HangResult {
                pid: 77,
                hung: true
            })
        );
        assert_eq!(
            decode_ui_message(IDS, WM_APP_UI_HANG_RESULT, 77, 0),
            Some(UiMsg::HangResult {
                pid: 77,
                hung: false
            })
        );
        assert_eq!(
            decode_ui_message(IDS, WM_HOTKEY, HOTKEY_ID, 0),
            Some(UiMsg::Hotkey)
        );
        assert_eq!(decode_ui_message(IDS, WM_HOTKEY, HOTKEY_ID + 1, 0), None); // someone else's hotkey
    }

    #[test]
    fn a_bar_is_accepted_only_from_the_ui_child() {
        assert!(accept_bar(0x10, 500, Some(500)));
        assert!(!accept_bar(0x10, 501, Some(500))); // another process
        assert!(!accept_bar(0x10, 500, None)); // no UI running
        assert!(!accept_bar(0x10, 0, Some(0))); // dead window: no pid
        assert!(!accept_bar(0, 500, Some(500)));
    }

    #[test]
    fn bar_set_has_no_duplicates_and_empties_on_take() {
        let mut b = BarSet::default();
        assert!(b.is_empty() && b.first().is_none());
        assert!(b.add(5));
        assert!(b.add(5));
        assert!(b.add(6));
        assert!(b.add(0)); // ignored
        assert_eq!(b.first(), Some(5));
        b.remove(5);
        assert_eq!(b.first(), Some(6));
        b.remove(99); // unknown: nothing happens
        assert_eq!(b.take_all(), vec![6]);
        assert!(b.is_empty());
    }

    #[test]
    fn bar_set_is_bounded() {
        let mut b = BarSet::default();
        for h in 1..=MAX_BARS as isize {
            assert!(b.add(h));
        }
        assert!(!b.add(1000));
        assert!(b.add(1)); // already known: fine
        assert_eq!(b.take_all().len(), MAX_BARS);
    }

    #[test]
    fn hang_gate_allows_one_check_at_a_time_and_spaces_them() {
        let mut g = HangGate::default();
        assert!(g.try_begin(1_000));
        assert!(!g.try_begin(1_001)); // in flight
        g.finish();
        assert!(!g.try_begin(1_000 + HANG_CHECK_MIN_INTERVAL_MS - 1)); // too soon
        assert!(g.try_begin(1_000 + HANG_CHECK_MIN_INTERVAL_MS));
        g.finish();
        g.reset(); // a new UI process
        assert!(g.try_begin(1_000 + HANG_CHECK_MIN_INTERVAL_MS + 1));
    }

    #[test]
    fn only_user_intent_events_start_a_hang_check() {
        for ev in [
            Event::Show,
            Event::TaskbarCreated,
            Event::Resume,
            Event::DisplayChange,
        ] {
            assert!(is_intent_event(ev), "{ev:?}");
        }
        for ev in [
            Event::Sweep,
            Event::Check,
            Event::Timer,
            Event::SettingChange,
            Event::ShellExited,
            Event::UiExited,
            Event::Close,
        ] {
            assert!(!is_intent_event(ev), "{ev:?}");
        }
    }
}
