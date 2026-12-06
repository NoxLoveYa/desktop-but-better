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
mod tests {
    use super::*;

    const TC: u32 = 0xC123;

    #[test]
    fn decode_maps_the_messages_of_5_4() {
        assert_eq!(decode(WM_DISPLAYCHANGE, 0, TC), Some(Event::DisplayChange));
        assert_eq!(
            decode(WM_SETTINGCHANGE, 0x2F, TC),
            Some(Event::SettingChange)
        ); // any wParam
        assert_eq!(decode(WM_SETTINGCHANGE, 0, TC), Some(Event::SettingChange));
        assert_eq!(decode(WM_APP_HIDE_SWEEP, 0, TC), Some(Event::Sweep));
        assert_eq!(decode(WM_APP_AUTOHIDE_CHECK, 0, TC), Some(Event::Check));
        assert_eq!(decode(WM_CLOSE, 0, TC), Some(Event::Close));
        assert_eq!(decode(TC, 0, TC), Some(Event::TaskbarCreated));
    }

    #[test]
    fn only_resume_automatic_counts_among_power_broadcasts() {
        assert_eq!(
            decode(WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC, TC),
            Some(Event::Resume)
        );
        for other in [0x4, 0x7, 0xA, 0x8013] {
            assert_eq!(decode(WM_POWERBROADCAST, other, TC), None, "{other:#x}");
        }
    }

    #[test]
    fn only_our_timer_id_counts() {
        assert_eq!(decode(WM_TIMER, TIMER_ID, TC), Some(Event::Timer));
        assert_eq!(decode(WM_TIMER, TIMER_ID + 1, TC), None);
    }

    #[test]
    fn unknown_messages_and_a_failed_registration_decode_to_nothing() {
        assert_eq!(decode(0x0001, 0, TC), None); // WM_CREATE
        assert_eq!(decode(WM_APP_SHOW, 0, TC), None); // the OS layer reads the hook bits
                                                      // RegisterWindowMessageW failed (0): message 0 (WM_NULL) is not TaskbarCreated.
        assert_eq!(decode(0, 0, 0), None);
    }

    #[test]
    fn event_set_coalesces_and_pops_in_order() {
        let mut s = EventSet::default();
        assert!(s.is_empty());
        s.insert(Event::Close);
        s.insert(Event::SettingChange);
        s.insert(Event::SettingChange);
        s.insert(Event::TaskbarCreated);
        assert_eq!(s.pop(), Some(Event::TaskbarCreated));
        assert_eq!(s.pop(), Some(Event::SettingChange));
        assert_eq!(s.pop(), Some(Event::Close)); // Close is last
        assert_eq!(s.pop(), None);
        assert!(s.is_empty());
    }

    #[test]
    fn every_event_has_its_own_bit() {
        let mut s = EventSet::default();
        for e in Event::ALL {
            s.insert(e);
        }
        let mut seen = Vec::new();
        while let Some(e) = s.pop() {
            seen.push(e);
        }
        assert_eq!(seen, Event::ALL);
        for (i, e) in Event::ALL.iter().enumerate() {
            assert_eq!(*e as usize, i);
        }
    }

    #[test]
    fn idle_timers_want_no_os_timer() {
        let t = Timers::default();
        assert_eq!(t.next_deadline(), None);
        let mut s = TimerSync::default();
        assert_eq!(s.sync(t.next_deadline(), 100), TimerCmd::Keep);
    }

    #[test]
    fn earliest_deadline_wins_and_rearming_replaces() {
        let mut t = Timers::default();
        t.arm(TimerKind::Reassert, 1000, 3000);
        t.arm(TimerKind::Settle, 1000, 300);
        assert_eq!(t.next_deadline(), Some(1300));
        t.arm(TimerKind::Settle, 1100, 300); // restarts the schedule
        assert_eq!(t.next_deadline(), Some(1400));
        t.cancel(TimerKind::Settle);
        assert_eq!(t.next_deadline(), Some(4000));
        t.cancel(TimerKind::Reassert);
        assert_eq!(t.next_deadline(), None);
    }

    #[test]
    fn take_due_disarms_only_what_is_due() {
        let mut t = Timers::default();
        t.arm(TimerKind::Settle, 0, 300);
        t.arm(TimerKind::Backoff, 0, 250);
        t.arm(TimerKind::Reassert, 0, 3000);
        assert!(t.take_due(249).is_empty());
        let d = t.take_due(300);
        assert!(d.has(TimerKind::Settle) && d.has(TimerKind::Backoff));
        assert!(!d.has(TimerKind::Reassert) && !d.has(TimerKind::WriteRetry));
        assert!(!t.is_armed(TimerKind::Settle) && t.is_armed(TimerKind::Reassert));
        assert_eq!(t.next_deadline(), Some(3000));
        assert!(t.take_due(300).is_empty()); // one-shot
    }

    #[test]
    fn clear_disarms_everything() {
        let mut t = Timers::default();
        t.arm(TimerKind::Settle, 0, 1);
        t.arm(TimerKind::WriteRetry, 0, 1);
        t.clear();
        assert_eq!(t.next_deadline(), None);
    }

    #[test]
    fn os_timer_is_touched_only_on_a_change_and_has_slack() {
        let mut s = TimerSync::default();
        assert_eq!(
            s.sync(Some(1300), 1000),
            TimerCmd::Set(300 + TIMER_SLACK_MS as u32)
        );
        assert_eq!(s.sync(Some(1300), 1050), TimerCmd::Keep);
        assert_eq!(
            s.sync(Some(1200), 1050),
            TimerCmd::Set(150 + TIMER_SLACK_MS as u32)
        );
        assert_eq!(s.sync(None, 1100), TimerCmd::Kill);
        assert_eq!(s.sync(None, 1100), TimerCmd::Keep);
    }

    #[test]
    fn a_deadline_in_the_past_still_sets_a_short_timer() {
        let mut s = TimerSync::default();
        assert_eq!(
            s.sync(Some(900), 1000),
            TimerCmd::Set(TIMER_SLACK_MS as u32)
        );
    }

    #[test]
    fn fired_timer_is_rearmed_when_deadlines_remain() {
        let mut t = Timers::default();
        let mut s = TimerSync::default();
        t.arm(TimerKind::Settle, 0, 300);
        assert!(matches!(s.sync(t.next_deadline(), 0), TimerCmd::Set(_)));
        // The OS timer fires (and is killed); the settle is due, the next one is armed by the handler.
        s.fired();
        t.take_due(300);
        t.arm(TimerKind::Settle, 300, 2000);
        assert_eq!(
            s.sync(t.next_deadline(), 300),
            TimerCmd::Set(2000 + TIMER_SLACK_MS as u32)
        );
        // Fired but nothing due and the handler armed nothing new: the deadline is re-armed, not lost.
        s.fired();
        assert!(matches!(s.sync(t.next_deadline(), 2000), TimerCmd::Set(_)));
    }

    #[test]
    fn hook_mode_follows_the_shell() {
        assert_eq!(hook_mode(true, Some(42)), HookMode::ShellPresent(42));
        assert_eq!(hook_mode(false, Some(42)), HookMode::ShellAbsent); // pid without a taskbar is not trusted
        assert_eq!(hook_mode(true, None), HookMode::ShellAbsent);
        assert_eq!(hook_mode(true, Some(0)), HookMode::ShellAbsent);
        assert_eq!(hook_mode(false, None), HookMode::ShellAbsent);
    }

    #[test]
    fn a_show_at_or_before_our_hide_is_stale() {
        assert!(!show_is_stale(100, None)); // nothing hidden yet
        assert!(show_is_stale(99, Some(100)));
        assert!(show_is_stale(100, Some(100))); // same tick: the settle check covers a real one
        assert!(!show_is_stale(101, Some(100)));
        // The 32-bit tick count wraps (about every 49.7 days): the order still holds.
        assert!(show_is_stale(u32::MAX - 5, Some(3)));
        assert!(!show_is_stale(3, Some(u32::MAX - 5)));
    }

    #[test]
    fn session_messages_of_6_5() {
        assert_eq!(
            session_message(WM_QUERYENDSESSION, 0, 0),
            Some(SessionMsg::Query)
        );
        assert_eq!(
            session_message(WM_QUERYENDSESSION, 1, 0),
            Some(SessionMsg::Query)
        );
        assert_eq!(
            session_message(WM_ENDSESSION, 1, 0),
            Some(SessionMsg::Ending { close_app: false })
        );
        assert_eq!(
            session_message(WM_ENDSESSION, 0, 0),
            Some(SessionMsg::Cancelled)
        );
        assert_eq!(session_message(WM_CLOSE, 1, 0), None);
        // Logoff and shutdown flags are not a Restart Manager close; the close-app bit is.
        const ENDSESSION_LOGOFF: usize = 0x8000_0000;
        assert_eq!(
            session_message(WM_ENDSESSION, 1, ENDSESSION_LOGOFF),
            Some(SessionMsg::Ending { close_app: false })
        );
        assert_eq!(
            session_message(WM_ENDSESSION, 1, ENDSESSION_CLOSEAPP),
            Some(SessionMsg::Ending { close_app: true })
        );
        assert_eq!(
            session_message(WM_ENDSESSION, 0, ENDSESSION_CLOSEAPP),
            Some(SessionMsg::Cancelled)
        );
        // They are not events of the reactor: decode leaves them alone.
        assert_eq!(decode(WM_ENDSESSION, 1, TC), None);
        assert_eq!(decode(WM_QUERYENDSESSION, 0, TC), None);
    }

    #[test]
    fn wake_index_follows_the_wait_set_order() {
        // [shell, watchdog, ui, messages]
        assert_eq!(
            classify_wake([true, true, true], 0),
            Some(Wake::ShellExited)
        );
        assert_eq!(
            classify_wake([true, true, true], 1),
            Some(Wake::WatchdogExited)
        );
        assert_eq!(classify_wake([true, true, true], 2), Some(Wake::UiExited));
        assert_eq!(classify_wake([true, true, true], 3), Some(Wake::Messages));
        // [shell, watchdog, messages]
        assert_eq!(
            classify_wake([true, true, false], 0),
            Some(Wake::ShellExited)
        );
        assert_eq!(
            classify_wake([true, true, false], 1),
            Some(Wake::WatchdogExited)
        );
        assert_eq!(classify_wake([true, true, false], 2), Some(Wake::Messages));
        // [shell, messages]
        assert_eq!(
            classify_wake([true, false, false], 0),
            Some(Wake::ShellExited)
        );
        assert_eq!(classify_wake([true, false, false], 1), Some(Wake::Messages));
        // [watchdog, messages]
        assert_eq!(
            classify_wake([false, true, false], 0),
            Some(Wake::WatchdogExited)
        );
        assert_eq!(classify_wake([false, true, false], 1), Some(Wake::Messages));
        // [ui, messages] and [shell, ui, messages]
        assert_eq!(classify_wake([false, false, true], 0), Some(Wake::UiExited));
        assert_eq!(classify_wake([false, false, true], 1), Some(Wake::Messages));
        assert_eq!(classify_wake([true, false, true], 1), Some(Wake::UiExited));
        assert_eq!(classify_wake([true, false, true], 2), Some(Wake::Messages));
        // [messages]
        assert_eq!(
            classify_wake([false, false, false], 0),
            Some(Wake::Messages)
        );
        // out of range
        assert_eq!(classify_wake([false, false, false], 1), None);
        assert_eq!(classify_wake([true, true, false], 3), None);
        assert_eq!(classify_wake([true, false, false], 2), None);
        assert_eq!(classify_wake([true, true, true], 4), None);
    }

    #[test]
    fn shell_watch_waits_on_the_process_only_when_present() {
        let w = ShellWatch::from(true, Some(7));
        assert_eq!((w.mode, w.wait_pid), (HookMode::ShellPresent(7), Some(7)));
        let w = ShellWatch::from(false, None);
        assert_eq!((w.mode, w.wait_pid), (HookMode::ShellAbsent, None));
    }
}
