//! PURE: message decoding, deferred-event set, timer bookkeeping and hook-mode choice for the event loop
//! (docs/taskbar-hide-restore.md 5.4, 5.5, 9.3). Build step 6. No OS calls; compiles and tests on any OS.
//!
//! The Windows layer (`os::windows::run`) turns raw window messages into [`Event`]s with [`decode`], keeps at most one
//! OS timer (armed for the earliest of the [`Timers`] deadlines, [`TimerSync`]) and picks the WinEvent hook mode with
//! [`hook_mode`].

/// Message numbers, so decoding needs no `windows` crate. `os::windows::run` has a test that they equal the OS values.
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_QUERYENDSESSION: u32 = 0x0011;
pub const WM_ENDSESSION: u32 = 0x0016;
pub const WM_SETTINGCHANGE: u32 = 0x001A;
pub const WM_DISPLAYCHANGE: u32 = 0x007E;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_POWERBROADCAST: u32 = 0x0218;
pub const WM_HOTKEY: u32 = 0x0312;
pub const WM_APP: u32 = 0x8000;
/// `PBT_APMRESUMEAUTOMATIC` (`wParam` of `WM_POWERBROADCAST`).
pub const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;

/// Private messages posted to the hidden window (5.4).
pub const WM_APP_HIDE_SWEEP: u32 = WM_APP + 1;
pub const WM_APP_AUTOHIDE_CHECK: u32 = WM_APP + 2;
/// Posted by the WinEvent callback (coalesced); the handler reads what the callback saw.
pub const WM_APP_SHOW: u32 = WM_APP + 3;
/// Posted by the UI hang check worker (docs/shell-design.md 3.4): `wParam` = UI pid, `lParam` = 1 when it did not answer.
/// Decoded by `supervise::decode_ui_message`, not by [`decode`].
pub const WM_APP_UI_HANG_RESULT: u32 = WM_APP + 4;
/// Posted by the foreground hook, installed only while the Windows taskbar is revealed (docs/shell-design.md 3.6):
/// `wParam` = the new foreground window. Decoded by `supervise::decode_ui_message`.
pub const WM_APP_FOREGROUND: u32 = WM_APP + 5;

/// The one OS timer id of the hidden window.
pub const TIMER_ID: usize = 1;
/// Debug builds: the one-shot timer of `--debug-panic` / `--debug-crash` (10). Never decoded as [`Event::Timer`].
pub const FAULT_TIMER_ID: usize = 2;

/// Extra milliseconds on every OS timer. `GetTickCount64` ticks about every 15.6 ms, so a timer can fire one tick
/// "early" against a deadline computed from it; the slack makes the deadline reached when the timer fires.
pub const TIMER_SLACK_MS: u64 = 16;

/// What the message loop tells the [`crate::reactor::Reactor`]. Fieldless, so a set of them fits in a `u16`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Event {
    /// Registered `TaskbarCreated` broadcast: explorer (re)started.
    TaskbarCreated = 0,
    /// `WM_DISPLAYCHANGE`.
    DisplayChange = 1,
    /// Any `WM_SETTINGCHANGE`: re-read the auto-hide state, sweep.
    SettingChange = 2,
    /// `WM_POWERBROADCAST` with `PBT_APMRESUMEAUTOMATIC`.
    Resume = 3,
    /// The hook saw a known taskbar window shown.
    Show = 4,
    /// The hook saw an unknown window of a taskbar class shown (new secondary taskbar, or explorer back): rebuild.
    Rediscover = 5,
    /// `WM_APP_HIDE_SWEEP`.
    Sweep = 6,
    /// `WM_APP_AUTOHIDE_CHECK`.
    Check = 7,
    /// The OS timer fired.
    Timer = 8,
    /// The shell process handle was signaled: explorer died.
    ShellExited = 9,
    /// The watchdog process handle was signaled: the watchdog died (5.4 C).
    WatchdogExited = 10,
    /// The UI process handle was signaled: `dbb-shell.exe` exited or died (docs/shell-design.md 3.4).
    UiExited = 11,
    /// `WM_CLOSE`: restore and exit. Last, so a deferred batch runs it after everything else.
    Close = 12,
}

impl Event {
    const ALL: [Event; 13] = [
        Event::TaskbarCreated,
        Event::DisplayChange,
        Event::SettingChange,
        Event::Resume,
        Event::Show,
        Event::Rediscover,
        Event::Sweep,
        Event::Check,
        Event::Timer,
        Event::ShellExited,
        Event::WatchdogExited,
        Event::UiExited,
        Event::Close,
    ];

    fn bit(self) -> u16 {
        1 << (self as u8)
    }
}

/// Turns a window message into an [`Event`]; `None` means "not ours: default handling".
///
/// `taskbar_created` is the id from `RegisterWindowMessageW("TaskbarCreated")` (0 if registering failed). `WM_APP_SHOW`
/// is not decoded here: the OS layer reads the hook's bits and picks [`Event::Show`] or [`Event::Rediscover`].
pub fn decode(msg: u32, wparam: usize, taskbar_created: u32) -> Option<Event> {
    match msg {
        WM_DISPLAYCHANGE => Some(Event::DisplayChange),
        WM_SETTINGCHANGE => Some(Event::SettingChange),
        WM_POWERBROADCAST if wparam == PBT_APMRESUMEAUTOMATIC => Some(Event::Resume),
        WM_APP_HIDE_SWEEP => Some(Event::Sweep),
        WM_APP_AUTOHIDE_CHECK => Some(Event::Check),
        WM_TIMER if wparam == TIMER_ID => Some(Event::Timer),
        WM_CLOSE => Some(Event::Close),
        m if taskbar_created != 0 && m == taskbar_created => Some(Event::TaskbarCreated),
        _ => None,
    }
}

/// The session-end messages (6.5). They are handled outside the [`Event`] set: `WM_ENDSESSION` must finish its work
/// before the window procedure returns, so it cannot wait for a busy context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionMsg {
    /// `WM_QUERYENDSESSION`: answer TRUE at once, never veto, do no work.
    Query,
    /// `WM_ENDSESSION` with `wParam = TRUE`: the session ends after we return, unless `close_app` (`lParam` has
    /// `ENDSESSION_CLOSEAPP`: the Restart Manager closes the app and the session, explorer included, goes on).
    Ending { close_app: bool },
    /// `WM_ENDSESSION` with `wParam = FALSE`: the logoff was cancelled; do nothing.
    Cancelled,
}

/// `lParam` bit of `WM_ENDSESSION`: the app is closed for a restart or an update, not because the session ends.
pub const ENDSESSION_CLOSEAPP: usize = 0x1;

pub fn session_message(msg: u32, wparam: usize, lparam: usize) -> Option<SessionMsg> {
    match msg {
        WM_QUERYENDSESSION => Some(SessionMsg::Query),
        WM_ENDSESSION if wparam != 0 => Some(SessionMsg::Ending {
            close_app: lparam & ENDSESSION_CLOSEAPP != 0,
        }),
        WM_ENDSESSION => Some(SessionMsg::Cancelled),
        _ => None,
    }
}

/// Why `MsgWaitForMultipleObjectsEx` returned (5.4 C).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    Messages,
    ShellExited,
    WatchdogExited,
    UiExited,
}

/// The wait set is `[shell?, watchdog?, ui?]` in that order (`has` says which are present), then the message queue.
/// `index` is the result minus `WAIT_OBJECT_0`; `None` for anything else (an abandoned handle, a bug).
pub fn classify_wake(has: [bool; 3], index: u32) -> Option<Wake> {
    let mut left = index;
    for (wake, present) in [Wake::ShellExited, Wake::WatchdogExited, Wake::UiExited]
        .into_iter()
        .zip(has)
    {
        if present {
            if left == 0 {
                return Some(wake);
            }
            left -= 1;
        }
    }
    (left == 0).then_some(Wake::Messages)
}

/// Events waiting for the thread-local context to be free. A sent message (a broadcast from explorer) can arrive while
/// a sweep is inside a synchronous call into explorer; the window procedure then only records the event here and the
/// outer handler runs it when it is done. A set, so a burst of equal events is one event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EventSet(u16);

impl EventSet {
    /// For `const` initialisers (thread-locals).
    pub const fn empty() -> Self {
        Self(0)
    }

    pub fn insert(&mut self, e: Event) {
        self.0 |= e.bit();
    }

    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }

    /// Removes and returns the event with the lowest number.
    pub fn pop(&mut self) -> Option<Event> {
        let e = Event::ALL.into_iter().find(|e| self.0 & e.bit() != 0)?;
        self.0 &= !e.bit();
        Some(e)
    }
}

/// The delayed work of the loop (5.5, 5.6, 6.7). One slot each; arming a kind again replaces its deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TimerKind {
    /// Settle check after a sweep (300 ms, then 2000 ms); the first one also runs the confirm check.
    Settle = 0,
    /// Fight breaker back-off expiry.
    Backoff = 1,
    /// `ADOPT_REASSERT_DELAY` after an adopted change to off.
    Reassert = 2,
    /// A sweep held back its `ABM_SETSTATE` (rate limit): sweep again when it may go out.
    WriteRetry = 3,
}

impl TimerKind {
    const ALL: [TimerKind; 4] = [
        TimerKind::Settle,
        TimerKind::Backoff,
        TimerKind::Reassert,
        TimerKind::WriteRetry,
    ];
}

/// Kinds whose deadline has passed, returned by [`Timers::take_due`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Due(u8);

impl Due {
    pub fn has(self, k: TimerKind) -> bool {
        self.0 & (1 << (k as u8)) != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// Deadlines in the `now` clock (`GetTickCount64`). Owns no OS timer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Timers {
    at: [Option<u64>; 4],
}

impl Timers {
    pub fn arm(&mut self, k: TimerKind, now: u64, delay_ms: u64) {
        self.at[k as usize] = Some(now.saturating_add(delay_ms));
    }

    pub fn cancel(&mut self, k: TimerKind) {
        self.at[k as usize] = None;
    }

    pub fn clear(&mut self) {
        self.at = [None; 4];
    }

    pub fn is_armed(&self, k: TimerKind) -> bool {
        self.at[k as usize].is_some()
    }

    /// The earliest deadline, `None` when idle: no OS timer then.
    pub fn next_deadline(&self) -> Option<u64> {
        self.at.iter().flatten().copied().min()
    }

    /// Disarms and reports every kind with `deadline <= now`.
    pub fn take_due(&mut self, now: u64) -> Due {
        let mut due = 0u8;
        for k in TimerKind::ALL {
            if self.at[k as usize].is_some_and(|d| d <= now) {
                self.at[k as usize] = None;
                due |= 1 << (k as u8);
            }
        }
        Due(due)
    }
}

/// What to do with the single OS timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerCmd {
    Keep,
    /// `SetTimer` with this many milliseconds (replaces the old one: same id).
    Set(u32),
    /// `KillTimer`.
    Kill,
}

/// Tracks which deadline the OS timer is armed for, so the loop calls `SetTimer` and `KillTimer` only on a change.
/// `SetTimer` repeats until killed: the OS layer calls [`TimerSync::fired`] and `KillTimer`s on every `WM_TIMER`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TimerSync {
    armed: Option<u64>,
}

impl TimerSync {
    /// Call after every handled event with [`Timers::next_deadline`].
    pub fn sync(&mut self, want: Option<u64>, now: u64) -> TimerCmd {
        if want == self.armed {
            return TimerCmd::Keep;
        }
        self.armed = want;
        match want {
            None => TimerCmd::Kill,
            Some(d) => TimerCmd::Set(
                d.saturating_sub(now)
                    .saturating_add(TIMER_SLACK_MS)
                    .min(0x7FFF_FFFF) as u32,
            ),
        }
    }

    /// The OS timer fired (and the caller killed it): nothing is armed any more.
    pub fn fired(&mut self) {
        self.armed = None;
    }
}

/// Which process the WinEvent hook listens to (5.4 A).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookMode {
    /// Only show events of the shell process.
    ShellPresent(u32),
    /// Explorer is not running or restarting: every process, until a valid taskbar shows.
    ShellAbsent,
}

/// The mode the hook should be in. `shell_pid` is only trusted when a taskbar was found for it.
pub fn hook_mode(have_taskbar: bool, shell_pid: Option<u32>) -> HookMode {
    match shell_pid {
        Some(pid) if have_taskbar && pid != 0 => HookMode::ShellPresent(pid),
        _ => HookMode::ShellAbsent,
    }
}

/// A show event is stale when explorer showed the window at or before the moment we last asked it to hide: our queued
/// `ShowWindowAsync` runs after that show, so it needs no new sweep (and counts as no fight). `event_time` is the
/// event's `dwmsEventTime` and `last_hide` the `GetTickCount64` stamp taken after our last hide, both as 32-bit tick
/// counts (they wrap together). `None`: we never hid anything. The tick is about 15.6 ms: a real show inside the same
/// tick as our hide is missed here and caught by the settle check (5.5).
pub fn show_is_stale(event_time: u32, last_hide: Option<u32>) -> bool {
    last_hide.is_some_and(|h| (event_time.wrapping_sub(h) as i32) <= 0)
}

/// The two pieces of shell state the loop follows: the hook mode and the process handle it waits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShellWatch {
    pub mode: HookMode,
    /// The pid to hold a wait handle for (`None` while explorer is absent).
    pub wait_pid: Option<u32>,
}

impl ShellWatch {
    pub fn from(have_taskbar: bool, shell_pid: Option<u32>) -> Self {
        let mode = hook_mode(have_taskbar, shell_pid);
        let wait_pid = match mode {
            HookMode::ShellPresent(pid) => Some(pid),
            HookMode::ShellAbsent => None,
        };
        Self { mode, wait_pid }
    }
}

#[cfg(test)]
mod tests;
