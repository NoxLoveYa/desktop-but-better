use super::*;
use crate::os::Taskbar;
use crate::policy::Timings;
use crate::state::{self, StateFile};
use crate::sweep::{Identity, Started};
use crate::Error;
use std::cell::RefCell;
use std::rc::Rc;

struct World {
    visible: Vec<bool>,
    autohide: bool,
    ignore_set: bool,
    invalidations: u32,
    get_states: u32,
    sets: u32,
    file: Option<String>,
    /// Explorer is slow: a hide stays queued (window still visible) until `flush`.
    lag: bool,
    queued: Vec<usize>,
    /// `focus_taskbar` calls.
    focused: u32,
    /// The monitor point of each `focus_taskbar` call.
    focus_points: Vec<Option<Point>>,
    /// What `foreground_surface` reads.
    fg: Surface,
}

type W = Rc<RefCell<World>>;

/// Explorer works through the queued hides.
fn flush(w: &W) {
    let mut w = w.borrow_mut();
    for i in std::mem::take(&mut w.queued) {
        w.visible[i] = false;
    }
}

struct FakeShell {
    w: W,
    cache: Vec<Taskbar>,
}

impl Shell for FakeShell {
    fn taskbars(&mut self) -> &[Taskbar] {
        let n = self.w.borrow().visible.len();
        self.cache = (0..n)
            .map(|i| Taskbar {
                hwnd: 0x100 + i as isize,
                is_primary: i == 0,
            })
            .collect();
        &self.cache
    }
    fn invalidate(&mut self) {
        self.w.borrow_mut().invalidations += 1;
    }
    fn is_visible(&self, t: &Taskbar) -> bool {
        self.w.borrow().visible[(t.hwnd - 0x100) as usize]
    }
    fn is_hung(&self, _t: &Taskbar) -> bool {
        false
    }
    fn autohide(&self) -> Option<bool> {
        let mut w = self.w.borrow_mut();
        w.get_states += 1;
        Some(w.autohide)
    }
    fn set_autohide(&self, on: bool) -> Result<()> {
        let mut w = self.w.borrow_mut();
        w.sets += 1;
        if !w.ignore_set {
            w.autohide = on;
        }
        Ok(())
    }
    fn hide_async(&self, t: &Taskbar) -> Result<()> {
        let mut w = self.w.borrow_mut();
        let i = (t.hwnd - 0x100) as usize;
        if w.lag {
            w.queued.push(i);
        } else {
            w.visible[i] = false;
        }
        Ok(())
    }
    fn show_async(&self, t: &Taskbar) -> Result<()> {
        self.w.borrow_mut().visible[(t.hwnd - 0x100) as usize] = true;
        Ok(())
    }
    fn taskbar_is_foreground(&self) -> bool {
        false
    }
    fn move_focus_to_desktop(&self) -> Result<()> {
        Ok(())
    }
    fn focus_taskbar(&self, point: Option<Point>) -> Result<()> {
        let mut w = self.w.borrow_mut();
        w.focused += 1;
        w.focus_points.push(point);
        Ok(())
    }
    fn foreground_surface(&self) -> Surface {
        self.w.borrow().fg
    }
}

struct FakeStore(W);

impl StateStore for FakeStore {
    fn read(&self) -> Result<Option<String>> {
        Ok(self.0.borrow().file.clone())
    }
    fn write(&self, s: &StateFile) -> Result<()> {
        self.0.borrow_mut().file = Some(state::serialize(s));
        Ok(())
    }
    fn delete(&self) -> Result<()> {
        self.0.borrow_mut().file = None;
        Ok(())
    }
}

fn world(autohide: bool, taskbars: usize) -> W {
    Rc::new(RefCell::new(World {
        visible: vec![true; taskbars],
        autohide,
        ignore_set: false,
        invalidations: 0,
        get_states: 0,
        sets: 0,
        file: None,
        lag: false,
        queued: vec![],
        focused: 0,
        focus_points: Vec::new(),
        fg: Surface::Ignored,
    }))
}

fn reactor(w: &W) -> Reactor<FakeShell, FakeStore> {
    let shell = FakeShell {
        w: w.clone(),
        cache: vec![],
    };
    let started = Guard::start(
        shell,
        FakeStore(w.clone()),
        Timings::default(),
        Identity { pid: 1, created: 2 },
        |_| None,
    );
    match started {
        Ok(Started::Guard(g)) => Reactor::new(g),
        _ => panic!("expected a guard"),
    }
}

fn all_hidden(w: &W) -> bool {
    w.borrow().visible.iter().all(|v| !v)
}

#[test]
fn start_requests_one_sweep_and_a_resync() {
    let w = world(true, 2);
    let mut r = reactor(&w);
    assert_eq!(
        r.start(),
        Effects {
            post_sweep: true,
            post_check: false,
            resync: true,
            hid: false,
            kill_ui: false
        }
    );
    assert_eq!(r.next_deadline(), None);
}

#[test]
fn a_burst_of_triggers_is_one_post_each() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    let first = r.handle(Event::SettingChange, 0);
    assert!(first.post_sweep && first.post_check);
    for ev in [
        Event::SettingChange,
        Event::Show,
        Event::Resume,
        Event::SettingChange,
    ] {
        let fx = r.handle(ev, 1);
        assert!(!fx.post_sweep && !fx.post_check, "{ev:?}");
    }
    // The posted sweep runs; the next trigger posts again.
    r.handle(Event::Sweep, 2);
    assert!(r.handle(Event::Show, 3).post_sweep);
}

#[test]
fn the_posted_check_runs_once_and_reads_the_state_once() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    let reads = w.borrow().get_states;
    r.handle(Event::SettingChange, 0);
    r.handle(Event::Check, 1);
    r.handle(Event::Check, 2); // nothing owed any more
    assert_eq!(w.borrow().get_states, reads + 1);
    assert!(r.handle(Event::SettingChange, 3).post_check);
}

#[test]
fn sweep_hides_and_the_settle_schedule_is_300_then_2000_then_idle() {
    let w = world(true, 2);
    let mut r = reactor(&w);
    r.start();
    let fx = r.handle(Event::Sweep, 1000);
    assert!(all_hidden(&w) && fx.resync);
    assert_eq!(r.next_deadline(), Some(1300));
    // First settle: nothing visible, nothing to hide; the next one is armed.
    r.handle(Event::Timer, 1300);
    assert_eq!(r.next_deadline(), Some(3300));
    r.handle(Event::Timer, 3300);
    assert_eq!(r.next_deadline(), None); // idle: no OS timer
    assert!(all_hidden(&w));
}

#[test]
fn settle_check_catches_a_reshow_without_event() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    w.borrow_mut().visible[0] = true; // explorer re-showed it and no event reached us
    r.handle(Event::Timer, 1300);
    assert!(all_hidden(&w));
    assert_eq!(r.next_deadline(), Some(1300 + 300)); // the hide restarted the schedule
}

#[test]
fn first_settle_runs_the_confirm_check_after_our_write() {
    let w = world(false, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    assert_eq!(w.borrow().sets, 1);
    assert!(r.guard_mut().confirm_pending());
    let reads = w.borrow().get_states;
    r.handle(Event::Timer, 1300);
    assert_eq!(w.borrow().get_states, reads + 1); // the confirm check
    assert!(!r.guard_mut().confirm_pending());
    r.handle(Event::Timer, 3300);
    assert_eq!(w.borrow().get_states, reads + 1); // only the first settle checks
}

#[test]
fn rate_limited_write_arms_the_retry_timer() {
    let w = world(false, 1);
    w.borrow_mut().ignore_set = true; // a policy blocks our write
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000); // write 1
    r.handle(Event::Timer, 1300); // confirm reads off; the sweep is rate limited
    assert!(r.timers.is_armed(TimerKind::WriteRetry));
    let sets = w.borrow().sets;
    r.handle(Event::Timer, 1300 + 1700 + 20); // retry deadline passed: write 2 goes out
    assert_eq!(w.borrow().sets, sets + 1);
}

#[test]
fn fight_breaker_arms_one_backoff_timer_and_the_expiry_sweeps() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    let mut t = 1000;
    for _ in 0..9 {
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t); // explorer shows it again, every time
        r.handle(Event::Sweep, t);
        t += 10;
    }
    // In back-off: a show event posts a sweep; the sweep does not hide and arms the back-off timer.
    w.borrow_mut().visible[0] = true;
    r.handle(Event::Show, t);
    r.handle(Event::Sweep, t);
    assert!(w.borrow().visible[0], "not hidden during back-off");
    assert!(r.timers.is_armed(TimerKind::Backoff));
    // Expiry: the sweep runs and hides.
    r.handle(Event::Timer, t + 300);
    assert!(all_hidden(&w));
}

/// Start-up on the owner's PC: the first sweep waits in `ABM_SETSTATE` while explorer applies it, so its hides stay
/// queued; the setting broadcast of our own write sweeps again and finds the windows still visible. Then explorer
/// shows the taskbar 7 times while it settles. That is 9 hiding sweeps in one second, but only 7 are evidence of
/// explorer showing again; the other two repeat a hide that is still queued.
#[test]
fn queued_hides_are_not_fight_evidence() {
    let w = world(false, 2);
    w.borrow_mut().lag = true;
    let mut r = reactor(&w);
    r.start();
    let fx = r.handle(Event::Sweep, 1000);
    assert!(fx.hid && w.borrow().sets == 1);
    // Our own write broadcasts a setting change; explorer has not processed the hide yet.
    r.handle(Event::SettingChange, 1010);
    r.handle(Event::Sweep, 1010);
    assert_eq!(w.borrow().queued.len(), 4, "the queued hide is asked again");
    flush(&w);
    let mut t = 1100;
    for i in 0..7 {
        w.borrow_mut().visible[0] = true; // explorer's own re-show
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        flush(&w);
        assert!(!r.guard_mut().policy_mut().in_backoff(t), "show {i}");
        t += 40;
    }
    assert!(all_hidden(&w));
    assert!(!r.timers.is_armed(TimerKind::Backoff));
}

/// Explorer re-shows the taskbar 5 to 7 times right after our ABM_SETSTATE (5.6): inside the grace window these
/// hide again but never count, even when there are more than the breaker allows.
#[test]
fn reshow_burst_after_our_write_never_backs_off() {
    let w = world(false, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000); // the write; the grace window is 1000..1300 (the fake write takes no time)
    assert_eq!(w.borrow().sets, 1);
    for i in 0..12u64 {
        let t = 1005 + i * 20;
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        assert!(
            all_hidden(&w) && !r.guard_mut().policy_mut().in_backoff(t),
            "show {i}"
        );
    }
    assert!(!r.timers.is_armed(TimerKind::Backoff));
    // The first sweep after the window reports the absorbed count (once).
    assert_eq!(r.guard_mut().policy_mut().take_absorbed(1245), None);
    assert_eq!(r.guard_mut().policy_mut().take_absorbed(1300), Some(12));
}

/// A loop that goes on after the window is a real fight: the breaker trips as before.
#[test]
fn a_loop_continuing_after_the_grace_window_still_trips_the_breaker() {
    let w = world(false, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    let mut t = 1005;
    for _ in 0..12 {
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        t += 20;
    }
    t = 1400; // the window ended at 1300
    let mut tripped = false;
    for _ in 0..9 {
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        tripped |= r.guard_mut().policy_mut().in_backoff(t);
        t += 10;
    }
    assert!(tripped, "9 counted hides in a second enter back-off");
}

/// The UI's app-bar calls (ABM_NEW / QUERYPOS / SETPOS on each monitor) make explorer re-show its taskbar many times
/// with no write of ours before: inside the layout grace window these never back off, and each work-area change
/// pushes the window on.
#[test]
fn app_bar_layout_burst_never_backs_off() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    let mut t = 2000;
    for i in 0..40u64 {
        if i % 8 == 0 {
            r.layout_changed(t); // an ABM_* call or SPI_SETWORKAREA
        }
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        assert!(
            all_hidden(&w) && !r.guard_mut().policy_mut().in_backoff(t),
            "show {i}"
        );
        t += 100; // 10 hides a second: more than the breaker allows, over 4 s
    }
    assert!(!r.timers.is_armed(TimerKind::Backoff));
}

/// A loop that goes on after the layout window is a real fight: the breaker trips as before.
#[test]
fn a_loop_after_the_layout_window_still_trips_the_breaker() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    r.layout_changed(1000); // window until 2500
    let mut t = 2500;
    let mut tripped = false;
    for _ in 0..9 {
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        tripped |= r.guard_mut().policy_mut().in_backoff(t);
        t += 10;
    }
    assert!(tripped);
}

/// A respawned UI does not inherit the back-off of the process before it.
#[test]
fn ui_start_resets_the_back_off() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    let mut t = 1000;
    for _ in 0..9 {
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        t += 10;
    }
    assert!(r.guard_mut().policy_mut().in_backoff(t));
    assert_eq!(r.guard_mut().policy_mut().backoff_level(), 1);
    r.ui_started(t);
    assert!(!r.guard_mut().policy_mut().in_backoff(t));
    assert_eq!(r.guard_mut().policy_mut().backoff_level(), 0);
    r.ui_ready();
    w.borrow_mut().visible[0] = true;
    r.handle(Event::Show, t);
    r.handle(Event::Sweep, t);
    assert!(all_hidden(&w), "sweeps run again at once");
}

#[test]
fn hides_without_a_show_event_never_enter_back_off() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    for t in 0..20u64 {
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Resume, t);
        r.handle(Event::Sweep, t);
        assert!(all_hidden(&w) && !r.guard_mut().policy_mut().in_backoff(t));
    }
    assert!(r.timers.is_armed(TimerKind::Settle)); // the settle check still follows each hide
}

#[test]
fn adopted_change_to_off_arms_reassert_then_the_check_and_write_follow() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    w.borrow_mut().autohide = false; // the user turns it off in Settings
    let fx = r.handle(Event::SettingChange, 5000);
    assert!(fx.post_check);
    r.handle(Event::Check, 5001);
    assert!(!r.guard_mut().restore_autohide());
    assert!(
        !state::parse(w.borrow().file.as_deref().unwrap())
            .unwrap()
            .restore_autohide
    );
    assert!(r.timers.is_armed(TimerKind::Reassert));
    let sets = w.borrow().sets;
    r.handle(Event::Sweep, 5002); // inside the delay: no write
    assert_eq!(w.borrow().sets, sets);
    // 3 s later: check, sweep, write.
    w.borrow_mut().visible[0] = true;
    r.handle(Event::Timer, 8100);
    assert_eq!(w.borrow().sets, sets + 1);
    assert!(w.borrow().autohide);
}

#[test]
fn adopted_change_to_on_cancels_reassert() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    w.borrow_mut().autohide = false;
    r.handle(Event::SettingChange, 5000);
    r.handle(Event::Check, 5000);
    assert!(r.timers.is_armed(TimerKind::Reassert));
    w.borrow_mut().autohide = true; // within 3 s: on again
    r.handle(Event::SettingChange, 6000);
    r.handle(Event::Check, 6000);
    assert!(!r.timers.is_armed(TimerKind::Reassert));
    assert!(r.guard_mut().restore_autohide());
}

#[test]
fn taskbar_created_resets_the_cache_cancels_reassert_and_sweeps() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    w.borrow_mut().autohide = false;
    r.handle(Event::SettingChange, 5000);
    r.handle(Event::Check, 5000);
    assert!(r.timers.is_armed(TimerKind::Reassert));
    r.handle(Event::Sweep, 5001); // the sweep the setting change posted
    let inv = w.borrow().invalidations;
    let fx = r.handle(Event::TaskbarCreated, 6000);
    assert!(fx.resync && fx.post_sweep);
    assert!(w.borrow().invalidations > inv);
    assert!(!r.timers.is_armed(TimerKind::Reassert));
    assert_eq!(r.guard_mut().tracker().cached(), None);
    // The next sweep runs the check inline first (cache unknown), then hides.
    let reads = w.borrow().get_states;
    r.handle(Event::Sweep, 6001);
    assert_eq!(w.borrow().get_states, reads + 1, "inline check");
    assert!(all_hidden(&w));
}

#[test]
fn display_change_and_new_window_rebuild_the_taskbar_list() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    for ev in [Event::DisplayChange, Event::Rediscover] {
        let inv = w.borrow().invalidations;
        let fx = r.handle(ev, 0);
        assert!(fx.resync, "{ev:?}");
        assert_eq!(w.borrow().invalidations, inv + 1, "{ev:?}");
        r.handle(Event::Sweep, 1); // consume the pending sweep
    }
    // A plain show event does not rebuild.
    let inv = w.borrow().invalidations;
    assert!(!r.handle(Event::Show, 2).resync);
    assert_eq!(w.borrow().invalidations, inv);
}

#[test]
fn shell_exit_forgets_the_auto_hide_cache_and_asks_for_a_resync() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    let fx = r.handle(Event::ShellExited, 0);
    assert!(fx.resync && !fx.post_sweep);
    assert_eq!(r.guard_mut().tracker().cached(), None);
}

#[test]
fn shutdown_clears_the_timers_and_restores() {
    let w = world(false, 2);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    assert!(r.next_deadline().is_some() && w.borrow().autohide && all_hidden(&w));
    let report = r.shutdown().unwrap();
    assert!(report.complete());
    assert_eq!(r.next_deadline(), None);
    assert!(!w.borrow().autohide);
    assert!(w.borrow().visible.iter().all(|v| *v));
    assert!(w.borrow().file.is_none());
}

#[test]
fn incomplete_restore_is_an_error_and_keeps_the_file() {
    let w = world(false, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    w.borrow_mut().visible.clear(); // explorer is gone
    assert!(matches!(r.shutdown(), Err(Error::Incomplete(_))));
    assert!(w.borrow().file.is_some());
}

/// A guard that hid the taskbar (auto-hide on, windows hidden), 3.6 tests start from here.
fn hidden_guard(w: &W) -> Reactor<FakeShell, FakeStore> {
    let mut r = reactor(w);
    r.start();
    r.handle(Event::Sweep, 1000);
    r.handle(Event::Timer, 1300);
    r.handle(Event::Timer, 3300);
    assert!(all_hidden(w) && r.next_deadline().is_none());
    r
}

#[test]
fn reveal_shows_the_taskbars_and_the_sweeps_leave_them_alone() {
    let w = world(true, 2);
    let mut r = hidden_guard(&w);
    let fx = r.reveal_start(5_000, false, None);
    assert_eq!(fx, Effects::default());
    assert!(
        w.borrow().visible.iter().all(|v| *v),
        "SW_SHOWNA on every taskbar"
    );
    assert!(r.reveal_active());
    // Explorer's show events, a setting broadcast and a display change all ask for sweeps: none hides.
    for ev in [
        Event::Show,
        Event::SettingChange,
        Event::DisplayChange,
        Event::Sweep,
        Event::Sweep,
    ] {
        r.handle(ev, 5_100);
    }
    r.handle(Event::Sweep, 5_200);
    assert!(w.borrow().visible.iter().all(|v| *v), "hiding is paused");
    // The paused sweep gave the "post again" permission back.
    assert!(r.handle(Event::SettingChange, 5_300).post_sweep);
}

#[test]
fn reveal_changes_neither_the_auto_hide_setting_nor_the_state_file() {
    let w = world(false, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000); // writes auto-hide on once
    r.handle(Event::Timer, 1300);
    r.handle(Event::Timer, 3300);
    let (sets, file) = (w.borrow().sets, w.borrow().file.clone());
    r.reveal_start(5_000, false, None);
    r.handle(Event::SettingChange, 5_100);
    r.handle(Event::Check, 5_100);
    r.handle(Event::Sweep, 5_100);
    r.foreground_changed(5_150, Surface::Taskbar);
    r.foreground_changed(5_200, Surface::Other);
    assert_eq!(w.borrow().sets, sets, "no ABM_SETSTATE");
    assert_eq!(
        w.borrow().file,
        file,
        "the state file keeps the original value"
    );
}

#[test]
fn the_focus_goes_to_the_taskbar_on_its_first_show_event_once() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    assert_eq!(
        w.borrow().focused,
        0,
        "the windows were hidden: wait until explorer has shown them"
    );
    r.handle(Event::Show, 5_010);
    r.handle(Event::Show, 5_020);
    assert_eq!(w.borrow().focused, 1);
}

#[test]
fn the_focus_goes_at_once_when_the_taskbars_are_visible_already() {
    let w = world(false, 1); // a guard that has not hidden anything yet
    let mut r = reactor(&w);
    r.reveal_start(0, false, None);
    assert_eq!(w.borrow().focused, 1);
    r.handle(Event::Show, 10);
    assert_eq!(w.borrow().focused, 1);
}

#[test]
fn the_focus_request_goes_to_the_monitor_of_the_request() {
    let w = world(false, 2);
    let mut r = reactor(&w);
    r.reveal_start(0, false, Some((2_500, 300)));
    assert_eq!(w.borrow().focus_points, [Some((2_500, 300))]);
    r.reveal_start(2_000, false, None);
    assert_eq!(w.borrow().focus_points, [Some((2_500, 300)), None]);
}

#[test]
fn repeated_reveal_starts_cannot_take_the_focus_in_a_loop() {
    let w = world(false, 1);
    let mut r = reactor(&w);
    r.reveal_start(0, false, None);
    r.reveal_start(300, false, None);
    r.reveal_start(999, false, None);
    assert_eq!(w.borrow().focused, 1, "one request per focus interval");
    r.reveal_start(1_000, false, None);
    assert_eq!(w.borrow().focused, 2);
    // The skipped request is gone, not postponed: a show event later does not take the focus either.
    r.reveal_start(1_200, false, None);
    r.handle(Event::Show, 1_300);
    assert_eq!(w.borrow().focused, 2);
}

#[test]
fn a_rediscovery_or_display_change_sends_the_focus_request_that_is_still_owed() {
    for ev in [Event::Rediscover, Event::DisplayChange] {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        assert_eq!(
            w.borrow().focused,
            0,
            "{ev:?}: the taskbar is not shown yet"
        );
        r.handle(ev, 5_020);
        assert_eq!(w.borrow().focused, 1, "{ev:?}");
        r.handle(ev, 5_030);
        r.handle(Event::Show, 5_040);
        assert_eq!(w.borrow().focused, 1, "{ev:?}: once");
    }
    // Without a reveal nothing is focused.
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.handle(Event::Rediscover, 5_000);
    assert_eq!(w.borrow().focused, 0);
}

#[test]
fn a_late_rediscovery_drops_the_owed_focus_request_instead_of_sending_it() {
    use crate::reveal::RESYNC_FOCUS_MS;
    for ev in [Event::Rediscover, Event::DisplayChange] {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        // A display change a few seconds later is not part of our show: no focus, and the request is gone.
        r.handle(ev, 5_000 + RESYNC_FOCUS_MS + 1);
        assert_eq!(w.borrow().focused, 0, "{ev:?}");
        r.handle(Event::Show, 5_000 + RESYNC_FOCUS_MS + 2);
        assert_eq!(w.borrow().focused, 0, "{ev:?}: dropped, not postponed");
        assert!(r.reveal_active(), "{ev:?}: the reveal itself goes on");
    }
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    r.handle(Event::Rediscover, 5_000 + crate::reveal::RESYNC_FOCUS_MS);
    assert_eq!(
        w.borrow().focused,
        1,
        "exactly at the bound the request still goes out"
    );
}

#[test]
fn an_ignored_foreground_is_read_again_and_a_real_one_ends_the_reveal() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    r.foreground_changed(5_010, Surface::Taskbar);
    assert_eq!(r.next_deadline(), None);
    // A launcher gives a hidden window the foreground, then shows it without a new foreground event.
    r.foreground_changed(6_000, Surface::Ignored);
    assert_eq!(r.next_deadline(), Some(6_000 + crate::reveal::RECHECK_MS));
    // Not due yet: nothing is read.
    assert!(!r.handle(Event::Timer, 6_500).post_sweep && r.reveal_active());
    // Due, the window is still hidden: re-armed.
    r.handle(Event::Timer, 7_000);
    assert!(r.reveal_active());
    assert_eq!(r.next_deadline(), Some(8_000));
    // Now it is visible: an app window. The reveal ends with a sweep.
    w.borrow_mut().fg = Surface::Other;
    let fx = r.handle(Event::Timer, 8_000);
    assert!(fx.post_sweep && !r.reveal_active());
    assert_eq!(r.next_deadline(), None);
}

#[test]
fn an_ignored_foreground_that_goes_back_to_the_taskbar_keeps_the_reveal_and_stops_the_timer() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, true, None);
    r.foreground_changed(5_100, Surface::Ignored);
    assert!(r.next_deadline().is_some());
    w.borrow_mut().fg = Surface::Taskbar;
    let fx = r.handle(Event::Timer, 6_100);
    assert!(!fx.post_sweep && r.reveal_active());
    assert_eq!(
        r.next_deadline(),
        None,
        "no timer while the taskbar has the focus"
    );
}

#[test]
fn an_ignored_foreground_that_never_shows_ends_the_reveal_at_the_bound() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, true, None);
    r.foreground_changed(5_000, Surface::Ignored); // the window stays hidden: fg stays Ignored
    let mut t;
    loop {
        t = r
            .next_deadline()
            .expect("a re-check is armed while the reveal runs");
        let fx = r.handle(Event::Timer, t);
        if !r.reveal_active() {
            assert!(fx.post_sweep);
            break;
        }
        assert!(t < 5_000 + crate::reveal::REVEAL_TIMEOUT_MS, "bounded");
    }
    assert_eq!(t, 5_000 + crate::reveal::REVEAL_TIMEOUT_MS);
    assert_eq!(r.next_deadline(), None);
}

#[test]
fn a_late_foreground_of_another_window_drops_the_focus_request() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    // An app took the focus 300 ms after the click: the taskbar's show event must not steal it back.
    r.foreground_changed(5_300, Surface::Other);
    r.handle(Event::Show, 5_310);
    assert_eq!(w.borrow().focused, 0);
    assert!(r.reveal_active(), "the timeout still ends the reveal");
    // The closing menu giving the focus back right away does not.
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    r.foreground_changed(5_050, Surface::Other);
    r.handle(Event::Show, 5_060);
    assert_eq!(w.borrow().focused, 1);
}

#[test]
fn the_foreground_leaving_the_taskbar_hides_again_with_a_sweep() {
    let w = world(true, 2);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    // The closing menu gives the focus back to the app first: still revealed.
    assert_eq!(
        r.foreground_changed(5_010, Surface::Other),
        Effects::default()
    );
    assert!(r.reveal_active());
    // The taskbar, then its flyout, keep it; so does a hidden window (an app before its tray menu).
    assert_eq!(
        r.foreground_changed(5_020, Surface::Taskbar),
        Effects::default()
    );
    assert_eq!(
        r.foreground_changed(5_030, Surface::Taskbar),
        Effects::default()
    );
    assert_eq!(
        r.foreground_changed(5_040, Surface::Ignored),
        Effects::default()
    );
    assert!(r.reveal_active());
    // An app takes the focus: the reveal ends and one sweep is posted.
    let fx = r.foreground_changed(5_050, Surface::Other);
    assert!(fx.post_sweep && !r.reveal_active());
    r.handle(Event::Sweep, 9_000);
    assert!(all_hidden(&w));
}

#[test]
fn the_hide_after_a_reveal_is_no_fight_evidence() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    // Many shows during the reveal (ours, and explorer's slide-in) must not push the breaker towards back-off.
    for round in 0..6u64 {
        r.reveal_start(5_000 + round * 1_000, false, None);
        for _ in 0..4 {
            r.handle(Event::Show, 5_000 + round * 1_000 + 1);
        }
        r.foreground_changed(5_000 + round * 1_000 + 2, Surface::Taskbar);
        r.foreground_changed(5_000 + round * 1_000 + 3, Surface::Other);
        r.handle(Event::Sweep, 5_500 + round * 1_000);
        assert!(all_hidden(&w), "round {round}");
    }
    assert!(!r.timers.is_armed(TimerKind::Backoff));
}

#[test]
fn the_timeout_ends_a_reveal_the_taskbar_never_got_the_focus_in() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    assert_eq!(
        r.next_deadline(),
        Some(5_000 + crate::reveal::REVEAL_TIMEOUT_MS)
    );
    let fx = r.handle(Event::Timer, 5_000 + crate::reveal::REVEAL_TIMEOUT_MS);
    assert!(fx.post_sweep && !r.reveal_active());
    r.handle(Event::Sweep, 15_100);
    assert!(all_hidden(&w));
    assert_eq!(r.reveal.deadline(), None);
}

#[test]
fn no_timeout_while_the_taskbar_has_the_focus() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    r.foreground_changed(5_001, Surface::Taskbar);
    assert_eq!(r.next_deadline(), None, "no OS timer needed");
    r.handle(Event::Timer, 600_000);
    assert!(r.reveal_active());
}

#[test]
fn reveal_false_hides_again_and_without_a_reveal_it_does_nothing() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    assert_eq!(r.reveal_stop(), Effects::default());
    r.reveal_start(5_000, false, None);
    let fx = r.reveal_stop();
    assert!(fx.post_sweep && !r.reveal_active());
    r.handle(Event::Sweep, 5_100);
    assert!(all_hidden(&w));
    assert_eq!(r.reveal.deadline(), None);
}

#[test]
fn a_second_reveal_start_renews_the_timeout() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    r.reveal_start(9_000, false, None);
    assert_eq!(
        r.next_deadline(),
        Some(9_000 + crate::reveal::REVEAL_TIMEOUT_MS)
    );
    assert!(
        !r.handle(Event::Timer, 5_000 + crate::reveal::REVEAL_TIMEOUT_MS)
            .post_sweep
    );
    assert!(r.reveal_active());
}

#[test]
fn quit_during_a_reveal_restores_as_usual() {
    let w = world(false, 2);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    r.reveal_start(5_000, false, None);
    let report = r.shutdown().unwrap();
    assert!(report.complete());
    assert!(!r.reveal_active());
    assert_eq!(r.next_deadline(), None);
    assert!(!w.borrow().autohide, "the original auto-hide value is back");
    assert!(w.borrow().visible.iter().all(|v| *v));
    assert!(w.borrow().file.is_none());
}

#[test]
fn explorer_restarting_ends_a_reveal() {
    for ev in [Event::TaskbarCreated, Event::ShellExited] {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        r.handle(ev, 5_100);
        assert!(!r.reveal_active(), "{ev:?}");
        assert_eq!(r.reveal.deadline(), None, "{ev:?}");
    }
}

// --- 3.7: the Windows taskbar stays until the UI shows a bar ---------------------------------------------------

/// A guard whose UI just started (a slow GPU start: no bar yet), the sweep of `start` posted but not yet run.
fn waiting_guard(w: &W) -> Reactor<FakeShell, FakeStore> {
    let mut r = reactor(w);
    r.start();
    r.ui_started(100);
    r
}

#[test]
fn nothing_is_hidden_while_the_ui_shows_no_bar() {
    let w = world(false, 2);
    let mut r = waiting_guard(&w);
    assert!(r.ui_waiting());
    // The first sweep (posted by `start`), the triggers and every timer leave the taskbar and the setting alone.
    for ev in [
        Event::Sweep,
        Event::SettingChange,
        Event::Check,
        Event::Show,
        Event::DisplayChange,
        Event::Sweep,
        Event::Resume,
    ] {
        r.handle(ev, 200);
    }
    r.handle(Event::Sweep, 250);
    r.handle(Event::Timer, 30_000);
    assert!(
        w.borrow().visible.iter().all(|v| *v),
        "the Windows taskbar is the user's taskbar"
    );
    assert_eq!(
        w.borrow().sets,
        0,
        "no ABM_SETSTATE: auto-hide is not turned on either"
    );
    // The paused sweeps gave the "post again" permission back.
    assert!(r.handle(Event::SettingChange, 31_000).post_sweep);
}

#[test]
fn the_ui_saying_ready_hides_the_taskbar_with_one_sweep() {
    let w = world(false, 2);
    let mut r = waiting_guard(&w);
    r.handle(Event::Sweep, 200);
    assert!(w.borrow().visible.iter().all(|v| *v));
    let fx = r.ui_ready();
    assert!(fx.post_sweep, "the hide the wait held back is asked for");
    assert!(!r.ui_waiting());
    r.handle(Event::Sweep, 17_000);
    assert!(
        all_hidden(&w),
        "hidden once the UI shows a bar, 17 s after it started"
    );
    assert!(
        w.borrow().autohide,
        "the auto-hide write the wait held back goes out now"
    );
    // Not evidence of a fight with explorer: the shows during the wait were ours.
    assert!(!r.guard_mut().policy_mut().in_backoff(17_000));
}

#[test]
fn ready_without_a_waiting_ui_changes_nothing() {
    let w = world(true, 1);
    let mut r = reactor(&w); // guard only: no UI was started
    r.start();
    assert!(!r.ui_waiting());
    assert_eq!(r.ui_ready(), Effects::default());
    r.handle(Event::Sweep, 0);
    assert!(
        all_hidden(&w),
        "the guard without a UI hides as it always did"
    );
}

#[test]
fn a_ui_that_exits_gives_the_taskbar_back_until_the_next_one_shows_a_bar() {
    let w = world(true, 2);
    let mut r = hidden_guard(&w);
    r.ui_started(5_000);
    r.ui_ready();
    r.handle(Event::Sweep, 5_100); // already hidden: nothing to do
    r.ui_down(); // the UI crashed
    assert!(
        w.borrow().visible.iter().all(|v| *v),
        "no dbb bar on the screen: the Windows taskbar is shown"
    );
    assert!(r.ui_waiting());
    assert_eq!(r.ui_wait.deadline(), None, "no running UI to wait for");
    r.handle(Event::Show, 5_200);
    r.handle(Event::Sweep, 5_300);
    assert!(
        w.borrow().visible.iter().all(|v| *v),
        "it stays while the respawn is pending"
    );
    assert_eq!(
        r.ui_ready(),
        Effects::default(),
        "a message of the dead UI still in flight is ignored"
    );
    r.ui_started(10_000); // the respawn
    assert!(r.ui_ready().post_sweep);
    r.handle(Event::Sweep, 10_400);
    assert!(all_hidden(&w));
}

#[test]
fn a_ui_that_never_shows_a_bar_is_terminated_at_the_deadline() {
    let w = world(false, 1);
    let mut r = waiting_guard(&w);
    let deadline = 100 + crate::supervise::UI_READY_TIMEOUT_MS;
    assert_eq!(r.next_deadline(), Some(deadline));
    assert!(!r.handle(Event::Timer, deadline - 1).kill_ui);
    let fx = r.handle(Event::Timer, deadline);
    assert!(
        fx.kill_ui,
        "the guard asks for the UI's termination: its exit goes through the respawn policy"
    );
    assert!(
        w.borrow().visible[0],
        "the Windows taskbar was never hidden"
    );
    assert_eq!(r.next_deadline(), None);
    assert!(!r.handle(Event::Timer, deadline + 1).kill_ui, "once");
}

#[test]
fn a_resume_during_the_start_gives_the_ui_a_new_deadline() {
    let w = world(false, 1);
    let mut r = waiting_guard(&w);
    // The machine slept through the first deadline (100 + 90 s) and wakes at 500 s.
    let woke = 500_000;
    assert!(!r.handle(Event::Resume, woke).kill_ui);
    let deadline = woke + crate::supervise::UI_READY_TIMEOUT_MS;
    assert_eq!(r.next_deadline(), Some(deadline));
    assert!(
        !r.handle(Event::Timer, deadline - 1).kill_ui,
        "a healthy UI is not killed at the resume"
    );
    assert!(
        r.handle(Event::Timer, deadline).kill_ui,
        "a UI still without a bar after the full wait is"
    );
    assert!(
        w.borrow().visible[0],
        "the Windows taskbar stayed all along"
    );
}

#[test]
fn a_ready_ui_is_never_terminated_for_being_slow() {
    let w = world(false, 1);
    let mut r = waiting_guard(&w);
    r.ui_ready();
    assert_eq!(r.next_deadline(), None);
    assert!(!r.handle(Event::Timer, u64::MAX / 2).kill_ui);
}

#[test]
fn a_reveal_during_the_wait_ends_without_hiding() {
    let w = world(false, 1);
    let mut r = waiting_guard(&w);
    r.reveal_start(1_000, false, None);
    r.reveal_stop();
    r.handle(Event::Sweep, 1_100);
    assert!(
        w.borrow().visible[0],
        "the end of the reveal asks for a sweep, which the wait still holds back"
    );
}

#[test]
fn quit_while_the_ui_waits_restores_as_usual() {
    let w = world(false, 2);
    let mut r = waiting_guard(&w);
    let report = r.shutdown().unwrap();
    assert!(report.complete());
    assert!(w.borrow().visible.iter().all(|v| *v));
    assert!(w.borrow().file.is_none());
}

#[test]
fn idle_reactor_has_no_deadline_after_a_quiet_start() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 0);
    r.handle(Event::Timer, 300);
    r.handle(Event::Timer, 2300);
    assert_eq!(r.next_deadline(), None);
}
