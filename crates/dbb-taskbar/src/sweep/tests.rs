use super::*;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Ev {
    GetState,
    SetAutohide(bool),
    Hide(isize),
    Show(isize),
    Focus,
    StateWrite { restore: bool },
    StateDelete,
}

struct Win {
    tb: Taskbar,
    visible: bool,
}

struct World {
    events: Vec<Ev>,
    autohide: bool,
    windows: Vec<Win>,
    hung: bool,
    foreground_taskbar: bool,
    /// A policy that ignores our write.
    ignore_set: bool,
    /// `ABM_GETSTATE` fails (explorer did not answer): `autohide()` is `None`.
    fail_get: bool,
    /// `ABM_SETSTATE` fails (explorer did not take the message).
    fail_set: bool,
    /// `ShowWindowAsync` fails (window gone).
    fail_hide: bool,
    file: Option<String>,
    fail_state_write: bool,
}

type W = Rc<RefCell<World>>;

fn world(autohide: bool, taskbars: usize) -> W {
    let windows = (0..taskbars)
        .map(|i| Win {
            tb: Taskbar {
                hwnd: 0x100 + i as isize,
                is_primary: i == 0,
            },
            visible: true,
        })
        .collect();
    Rc::new(RefCell::new(World {
        events: vec![],
        autohide,
        windows,
        hung: false,
        foreground_taskbar: false,
        ignore_set: false,
        fail_get: false,
        fail_set: false,
        fail_hide: false,
        file: None,
        fail_state_write: false,
    }))
}

struct FakeShell {
    w: W,
    cache: Vec<Taskbar>,
}

impl FakeShell {
    fn new(w: &W) -> Self {
        Self {
            w: w.clone(),
            cache: vec![],
        }
    }
}

impl Shell for FakeShell {
    fn taskbars(&mut self) -> &[Taskbar] {
        self.cache = self
            .w
            .borrow()
            .windows
            .iter()
            .map(|x| x.tb.clone())
            .collect();
        &self.cache
    }
    fn invalidate(&mut self) {}
    fn is_visible(&self, t: &Taskbar) -> bool {
        self.w
            .borrow()
            .windows
            .iter()
            .any(|x| x.tb == *t && x.visible)
    }
    fn is_hung(&self, _t: &Taskbar) -> bool {
        self.w.borrow().hung
    }
    fn autohide(&self) -> Option<bool> {
        let mut w = self.w.borrow_mut();
        if w.windows.is_empty() {
            return None;
        }
        w.events.push(Ev::GetState);
        if w.fail_get {
            return None;
        }
        Some(w.autohide)
    }
    fn set_autohide(&self, on: bool) -> Result<()> {
        let mut w = self.w.borrow_mut();
        w.events.push(Ev::SetAutohide(on));
        if w.fail_set {
            return Err(Error::Os {
                code: 0,
                op: "ABM_SETSTATE (no answer)",
            });
        }
        if !w.ignore_set {
            w.autohide = on;
        }
        Ok(())
    }
    fn hide_async(&self, t: &Taskbar) -> Result<()> {
        let mut w = self.w.borrow_mut();
        w.events.push(Ev::Hide(t.hwnd));
        if w.fail_hide {
            return Err(Error::Os {
                code: 1400,
                op: "ShowWindowAsync",
            });
        }
        for x in w.windows.iter_mut().filter(|x| x.tb == *t) {
            x.visible = false;
        }
        Ok(())
    }
    fn show_async(&self, t: &Taskbar) -> Result<()> {
        let mut w = self.w.borrow_mut();
        w.events.push(Ev::Show(t.hwnd));
        for x in w.windows.iter_mut().filter(|x| x.tb == *t) {
            x.visible = true;
        }
        Ok(())
    }
    fn taskbar_is_foreground(&self) -> bool {
        self.w.borrow().foreground_taskbar
    }
    fn move_focus_to_desktop(&self) -> Result<()> {
        let mut w = self.w.borrow_mut();
        w.events.push(Ev::Focus);
        w.foreground_taskbar = false;
        Ok(())
    }
    fn focus_taskbar(&self, _point: Option<crate::reveal::Point>) -> Result<()> {
        Ok(())
    }
    fn foreground_surface(&self) -> crate::reveal::Surface {
        crate::reveal::Surface::Ignored
    }
}

struct FakeStore(W);

impl StateStore for FakeStore {
    fn read(&self) -> Result<Option<String>> {
        Ok(self.0.borrow().file.clone())
    }
    fn write(&self, s: &StateFile) -> Result<()> {
        let mut w = self.0.borrow_mut();
        if w.fail_state_write {
            return Err(Error::StateFile("disk full".into()));
        }
        w.events.push(Ev::StateWrite {
            restore: s.restore_autohide,
        });
        w.file = Some(state::serialize(s));
        Ok(())
    }
    fn delete(&self) -> Result<()> {
        let mut w = self.0.borrow_mut();
        w.events.push(Ev::StateDelete);
        w.file = None;
        Ok(())
    }
}

const ME: Identity = Identity {
    pid: 10,
    created: 99,
};

fn start(w: &W) -> Box<Guard<FakeShell, FakeStore>> {
    match Guard::start(
        FakeShell::new(w),
        FakeStore(w.clone()),
        Timings::default(),
        ME,
        |_| None,
    )
    .unwrap()
    {
        Started::Guard(g) => g,
        _ => panic!("expected a guard"),
    }
}

fn take(w: &W) -> Vec<Ev> {
    std::mem::take(&mut w.borrow_mut().events)
}

fn count(evs: &[Ev], f: impl Fn(&Ev) -> bool) -> usize {
    evs.iter().filter(|e| f(e)).count()
}

fn pos(evs: &[Ev], e: &Ev) -> usize {
    evs.iter()
        .position(|x| x == e)
        .unwrap_or_else(|| panic!("{e:?} not in {evs:?}"))
}

// --- start ---

#[test]
fn state_file_is_written_before_the_first_change() {
    for (current, want) in [(false, false), (true, true)] {
        let w = world(current, 2);
        let mut g = start(&w);
        g.hide_sweep(1000);
        let ev = take(&w);
        assert_eq!(ev[0], Ev::GetState); // start reads once
        assert_eq!(ev[1], Ev::StateWrite { restore: want });
        let first_change = ev
            .iter()
            .position(|e| matches!(e, Ev::SetAutohide(_) | Ev::Hide(_)))
            .unwrap();
        assert!(1 < first_change, "{ev:?}");
        let f = state::parse(w.borrow().file.as_deref().unwrap()).unwrap();
        assert_eq!((f.pid, f.pid_created, f.restore_autohide), (10, 99, want));
    }
}

#[test]
fn failed_state_write_changes_nothing() {
    let w = world(false, 2);
    w.borrow_mut().fail_state_write = true;
    let r = Guard::start(
        FakeShell::new(&w),
        FakeStore(w.clone()),
        Timings::default(),
        ME,
        |_| None,
    );
    assert!(matches!(r, Err(Error::StateFile(_))));
    assert!(!take(&w)
        .iter()
        .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::Hide(_) | Ev::Show(_))));
}

#[test]
fn another_instance_changes_nothing() {
    let w = world(true, 2);
    w.borrow_mut().file = Some(state::serialize(&StateFile {
        pid: 5,
        pid_created: 7,
        restore_autohide: false,
    }));
    let r = Guard::start(
        FakeShell::new(&w),
        FakeStore(w.clone()),
        Timings::default(),
        ME,
        |pid| {
            assert_eq!(pid, 5);
            Some(7)
        },
    );
    assert!(matches!(r, Ok(Started::AnotherInstance)));
    let ev = take(&w);
    assert!(!ev.iter().any(|e| !matches!(e, Ev::GetState)), "{ev:?}");
}

#[test]
fn no_taskbar_reads_and_writes_nothing() {
    let w = world(false, 0);
    let r = Guard::start(
        FakeShell::new(&w),
        FakeStore(w.clone()),
        Timings::default(),
        ME,
        |_| None,
    );
    assert!(matches!(r, Ok(Started::NoTaskbar)));
    assert!(take(&w).is_empty());
    assert!(w.borrow().file.is_none());
}

#[test]
fn unclean_exit_file_is_adopted_by_the_restore_rule() {
    // Crash left the forced state: file says the original was off, current is on. Off must stay the original.
    let w = world(true, 1);
    w.borrow_mut().file = Some(state::serialize(&StateFile {
        pid: 5,
        pid_created: 7,
        restore_autohide: false,
    }));
    let g = start(&w);
    assert!(!g.restore_autohide());
    assert!(take(&w).contains(&Ev::StateWrite { restore: false }));
    // And the original-on case.
    let w = world(true, 1);
    w.borrow_mut().file = Some(state::serialize(&StateFile {
        pid: 5,
        pid_created: 7,
        restore_autohide: true,
    }));
    assert!(start(&w).restore_autohide());
}

// --- hide sweep ---

#[test]
fn autohide_is_set_before_any_hide_and_focus_moves_before_hide() {
    let w = world(false, 2);
    w.borrow_mut().foreground_taskbar = true;
    let mut g = start(&w);
    take(&w);
    let r = g.hide_sweep(1000);
    let ev = take(&w);
    assert_eq!(r.hid, 2);
    assert!(r.autohide_written && r.focus_moved);
    let set = pos(&ev, &Ev::SetAutohide(true));
    let focus = pos(&ev, &Ev::Focus);
    let h1 = pos(&ev, &Ev::Hide(0x100));
    let h2 = pos(&ev, &Ev::Hide(0x101));
    assert!(set < focus && focus < h1 && focus < h2, "{ev:?}");
    assert_eq!(r.settle_ms, Some(300));
    assert!(g.confirm_pending());
}

#[test]
fn nothing_visible_and_autohide_on_does_nothing() {
    let w = world(true, 2);
    let mut g = start(&w);
    g.hide_sweep(1000);
    take(&w);
    let r = g.hide_sweep(1100);
    assert!(take(&w).is_empty());
    assert_eq!(r, SweepReport::default());
}

#[test]
fn nothing_visible_but_autohide_off_writes_only() {
    let w = world(false, 2);
    let mut g = start(&w);
    for x in &mut w.borrow_mut().windows {
        x.visible = false;
    }
    take(&w);
    let r = g.hide_sweep(1000);
    assert_eq!(take(&w), vec![Ev::SetAutohide(true)]);
    assert_eq!((r.hid, r.autohide_written), (0, true));
    assert_eq!(r.settle_ms, Some(300)); // so the confirm check has a timer
}

#[test]
fn setstate_skipped_when_state_already_matches() {
    let w = world(true, 2);
    let mut g = start(&w);
    take(&w);
    let r = g.hide_sweep(1000);
    let ev = take(&w);
    assert!(!r.autohide_written);
    assert_eq!(count(&ev, |e| matches!(e, Ev::SetAutohide(_))), 0);
    assert_eq!(r.hid, 2);
}

#[test]
fn getstate_is_read_only_by_the_check() {
    let w = world(false, 2);
    let mut g = start(&w); // one read at start
    take(&w);
    g.hide_sweep(1000);
    g.hide_sweep(1100);
    for x in &mut w.borrow_mut().windows {
        x.visible = true; // explorer re-showed
    }
    g.hide_sweep(3000);
    assert_eq!(count(&take(&w), |e| *e == Ev::GetState), 0);
    // The check does read it.
    assert!(g.check_autohide(3500).unwrap().is_some());
    assert_eq!(take(&w), vec![Ev::GetState]);
}

#[test]
fn unknown_cache_runs_the_check_inline_first() {
    let w = world(false, 1);
    let mut g = start(&w);
    g.explorer_restarted();
    take(&w);
    g.hide_sweep(5000);
    let ev = take(&w);
    assert_eq!(ev[0], Ev::GetState);
    assert!(pos(&ev, &Ev::GetState) < pos(&ev, &Ev::SetAutohide(true)));
}

#[test]
fn adoption_rewrites_the_state_file_before_any_setstate() {
    // dbb holds auto-hide on; the user turns it off in Settings.
    let w = world(true, 1);
    let mut g = start(&w);
    g.hide_sweep(1000);
    assert!(g.restore_autohide());
    w.borrow_mut().autohide = false;
    take(&w);
    let obs = g.check_autohide(10_000).unwrap().unwrap();
    assert_eq!(obs.adopted, Some(false));
    assert_eq!(obs.timer, ReassertTimer::Arm(3000));
    // Sweep inside the re-assert delay: no write, and the retry time is reported.
    w.borrow_mut().windows[0].visible = true;
    let r = g.hide_sweep(11_000);
    assert!(!r.autohide_written);
    assert_eq!(r.write_retry_ms, Some(2000));
    // After the delay: the write goes out, after the state file.
    w.borrow_mut().windows[0].visible = true;
    let r = g.hide_sweep(13_500);
    assert!(r.autohide_written);
    let ev = take(&w);
    assert!(
        pos(&ev, &Ev::StateWrite { restore: false }) < pos(&ev, &Ev::SetAutohide(true)),
        "{ev:?}"
    );
    assert!(
        !state::parse(w.borrow().file.as_deref().unwrap())
            .unwrap()
            .restore_autohide
    );
    assert!(!g.restore_autohide());
}

#[test]
fn failed_adoption_write_blocks_setstate_until_retried() {
    let w = world(true, 1);
    let mut g = start(&w);
    w.borrow_mut().autohide = false;
    w.borrow_mut().fail_state_write = true;
    assert!(g.check_autohide(1000).is_err());
    take(&w);
    w.borrow_mut().windows[0].visible = true;
    let r = g.hide_sweep(10_000); // delay over, but the file is stale
    assert!(!r.autohide_written);
    assert_eq!(count(&take(&w), |e| matches!(e, Ev::SetAutohide(_))), 0);
    w.borrow_mut().fail_state_write = false;
    w.borrow_mut().windows[0].visible = true;
    let r = g.hide_sweep(10_100);
    assert!(r.autohide_written);
    let ev = take(&w);
    assert!(pos(&ev, &Ev::StateWrite { restore: false }) < pos(&ev, &Ev::SetAutohide(true)));
}

#[test]
fn setstate_is_rate_limited() {
    let w = world(false, 1);
    w.borrow_mut().ignore_set = true; // a policy blocks the write; state stays off
    let mut g = start(&w);
    assert!(g.hide_sweep(1000).autohide_written);
    g.check_autohide(1300).unwrap(); // confirm check reads off
    w.borrow_mut().windows[0].visible = true;
    let r = g.hide_sweep(1500);
    assert!(!r.autohide_written);
    assert_eq!(r.write_retry_ms, Some(1500));
}

#[test]
fn unconfirmed_writes_stop_at_the_cap() {
    let w = world(false, 1);
    w.borrow_mut().ignore_set = true;
    let mut g = start(&w);
    let mut t = 1000;
    let mut writes = 0;
    for _ in 0..10 {
        w.borrow_mut().windows[0].visible = true;
        if g.hide_sweep(t).autohide_written {
            writes += 1;
        }
        t += 300;
        g.check_autohide(t).unwrap(); // confirm check: reads off, unconfirmed
        t += 2500; // past the rate limit
    }
    assert_eq!(writes, 3);
}

#[test]
fn hung_taskbar_skips_synchronous_calls_but_still_hides() {
    let w = world(false, 2);
    let mut g = start(&w);
    w.borrow_mut().hung = true;
    w.borrow_mut().foreground_taskbar = true;
    take(&w);
    let r = g.hide_sweep(1000);
    let ev = take(&w);
    assert_eq!(r.hid, 2);
    assert!(
        !ev.iter()
            .any(|e| matches!(e, Ev::GetState | Ev::SetAutohide(_) | Ev::Focus)),
        "{ev:?}"
    );
    assert!(g.check_autohide(2000).unwrap().is_none());
    assert!(take(&w).is_empty());
}

#[test]
fn focus_move_is_rate_limited() {
    let w = world(true, 1);
    let mut g = start(&w);
    w.borrow_mut().foreground_taskbar = true;
    assert!(g.hide_sweep(1000).focus_moved);
    w.borrow_mut().windows[0].visible = true;
    w.borrow_mut().foreground_taskbar = true;
    assert!(!g.hide_sweep(1500).focus_moved);
    w.borrow_mut().windows[0].visible = true;
    w.borrow_mut().foreground_taskbar = true;
    assert!(g.hide_sweep(2100).focus_moved);
}

#[test]
fn vanished_window_does_not_stop_the_sweep() {
    let w = world(true, 2);
    let mut g = start(&w);
    w.borrow_mut().fail_hide = true;
    let r = g.hide_sweep(1000);
    assert_eq!(r.hid, 0);
    assert_eq!(count(&take(&w), |e| matches!(e, Ev::Hide(_))), 2);
    assert_eq!(r.settle_ms, None);
}

#[test]
fn no_taskbars_ends_the_sweep() {
    let w = world(true, 1);
    let mut g = start(&w);
    w.borrow_mut().windows.clear();
    take(&w);
    let r = g.hide_sweep(1000);
    assert_eq!(r.outcome, SweepOutcome::NoTaskbars);
    assert!(take(&w).is_empty());
    // The sweep ended: the next one starts normally (end_sweep ran).
    assert_ne!(g.hide_sweep(1100).outcome, SweepOutcome::Reentered);
}

#[test]
fn fight_breaker_backs_off() {
    let w = world(true, 1);
    let mut g = start(&w);
    let mut last = SweepReport::default();
    for i in 0..9 {
        w.borrow_mut().windows[0].visible = true;
        last = g.hide_sweep(1000 + i * 10);
    }
    assert!(last.backoff.is_some());
    assert!(matches!(
        g.hide_sweep(1100).outcome,
        SweepOutcome::BackOff {
            arm_timer_ms: Some(_)
        }
    ));
}

// --- restore ---

#[test]
fn restore_applies_the_restore_rule_for_all_pairs() {
    // (restore_autohide in memory, current) -> value put back
    for (restore, current, target) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        let w = world(current, 2);
        let mut sh = FakeShell::new(&w);
        let r = restore_taskbars(&mut sh, Some(restore));
        assert_eq!(
            r.target,
            Some(target),
            "restore={restore} current={current}"
        );
        assert_eq!(w.borrow().autohide, target);
        let sets = count(&w.borrow().events, |e| matches!(e, Ev::SetAutohide(_)));
        assert_eq!(sets, usize::from(current != target));
        assert_eq!(r.autohide_set, (current != target).then_some(target));
    }
}

#[test]
fn restore_shows_only_hidden_windows_and_is_idempotent() {
    let w = world(true, 3);
    w.borrow_mut().windows[1].visible = false;
    let mut sh = FakeShell::new(&w);
    let r = restore_taskbars(&mut sh, Some(false));
    assert_eq!((r.shown, r.autohide_set), (1, Some(false)));
    let ev = take(&w);
    assert_eq!(
        ev.iter()
            .filter(|e| matches!(e, Ev::Show(_)))
            .collect::<Vec<_>>(),
        vec![&Ev::Show(0x101)]
    );
    // Second run: nothing to send.
    let r = restore_taskbars(&mut sh, Some(false));
    assert_eq!((r.shown, r.autohide_set), (0, None));
    assert!(!take(&w)
        .iter()
        .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::Show(_))));
}

#[test]
fn restore_without_a_value_leaves_autohide_alone() {
    let w = world(true, 2);
    w.borrow_mut().windows[0].visible = false;
    let mut sh = FakeShell::new(&w);
    let r = restore_taskbars(&mut sh, None);
    assert_eq!((r.shown, r.target, r.autohide_set), (1, None, None));
    assert!(w.borrow().autohide);
    assert!(!take(&w)
        .iter()
        .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::GetState)));
}

#[test]
fn restore_hung_skips_the_app_bar_write() {
    let w = world(true, 1);
    w.borrow_mut().hung = true;
    w.borrow_mut().windows[0].visible = false;
    let mut sh = FakeShell::new(&w);
    let r = restore_taskbars(&mut sh, Some(false));
    assert!(r.skipped_hung && !r.complete());
    let ev = take(&w);
    assert!(!ev
        .iter()
        .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::GetState)));
    assert!(ev.contains(&Ev::Show(0x100))); // async show still goes out
}

#[test]
fn guard_restore_puts_back_the_original_and_deletes_the_file() {
    let w = world(false, 2);
    let mut g = start(&w);
    g.hide_sweep(1000);
    assert!(w.borrow().autohide);
    take(&w);
    let r = g.restore().unwrap();
    assert!(r.complete());
    assert!(!w.borrow().autohide);
    assert!(w.borrow().windows.iter().all(|x| x.visible));
    assert!(w.borrow().file.is_none());
    assert!(take(&w).contains(&Ev::StateDelete));
}

#[test]
fn guard_restore_keeps_the_file_when_incomplete() {
    let w = world(false, 1);
    let mut g = start(&w);
    g.hide_sweep(1000);
    w.borrow_mut().hung = true;
    assert!(matches!(g.restore(), Err(Error::Incomplete(_))));
    assert!(w.borrow().file.is_some());
}

#[test]
fn guard_restore_honours_a_user_change_nobody_reported() {
    // Original on, user turned it off while we held it on and no trigger fired: off wins (6.7 step 5).
    let w = world(true, 1);
    let mut g = start(&w);
    w.borrow_mut().autohide = false;
    let r = g.restore().unwrap();
    assert_eq!(r.target, Some(false));
    assert!(!w.borrow().autohide);
}

// --- restore from the state file (--restore) ---

fn put_file(w: &W, restore: bool) {
    w.borrow_mut().file = Some(state::serialize(&StateFile {
        pid: 5,
        pid_created: 7,
        restore_autohide: restore,
    }));
}

#[test]
fn restore_from_file_end_to_end_and_idempotent() {
    // The dev sweep left: auto-hide forced on, windows hidden, file says original off.
    let w = world(true, 2);
    for x in &mut w.borrow_mut().windows {
        x.visible = false;
    }
    put_file(&w, false);
    let mut sh = FakeShell::new(&w);
    let store = FakeStore(w.clone());
    let r = restore_from_store(&mut sh, &store).unwrap();
    assert_eq!(
        r,
        RestoreOutcome::Restored {
            autohide: false,
            shown: 2
        }
    );
    assert!(!w.borrow().autohide);
    assert!(w.borrow().windows.iter().all(|x| x.visible));
    assert!(w.borrow().file.is_none());
    // Second run: nothing left.
    take(&w);
    assert_eq!(
        restore_from_store(&mut sh, &store).unwrap(),
        RestoreOutcome::NothingToRestore
    );
    assert!(!take(&w)
        .iter()
        .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::Show(_) | Ev::StateWrite { .. })));
}

#[test]
fn restore_from_file_original_on_stays_on() {
    let w = world(true, 1);
    w.borrow_mut().windows[0].visible = false;
    put_file(&w, true);
    let mut sh = FakeShell::new(&w);
    let r = restore_from_store(&mut sh, &FakeStore(w.clone())).unwrap();
    assert_eq!(
        r,
        RestoreOutcome::Restored {
            autohide: true,
            shown: 1
        }
    );
    assert!(w.borrow().autohide);
    assert_eq!(
        count(&w.borrow().events, |e| matches!(e, Ev::SetAutohide(_))),
        0
    );
}

#[test]
fn restore_without_a_file_shows_hidden_windows_and_leaves_autohide() {
    let w = world(true, 2);
    w.borrow_mut().windows[1].visible = false;
    let mut sh = FakeShell::new(&w);
    let r = restore_from_store(&mut sh, &FakeStore(w.clone())).unwrap();
    assert_eq!(r, RestoreOutcome::ShownOnly { shown: 1 });
    assert!(w.borrow().autohide);
}

#[test]
fn restore_with_a_corrupt_file_does_not_guess() {
    let w = world(true, 1);
    w.borrow_mut().windows[0].visible = false;
    w.borrow_mut().file = Some("garbage".into());
    let mut sh = FakeShell::new(&w);
    let r = restore_from_store(&mut sh, &FakeStore(w.clone())).unwrap();
    assert_eq!(r, RestoreOutcome::ShownOnly { shown: 1 });
    assert!(w.borrow().autohide);
    assert!(w.borrow().file.is_none());
}

#[test]
fn restore_without_taskbar_or_with_hung_explorer_keeps_the_file() {
    let w = world(true, 0);
    put_file(&w, false);
    let mut sh = FakeShell::new(&w);
    assert!(matches!(
        restore_from_store(&mut sh, &FakeStore(w.clone())),
        Err(Error::Incomplete(_))
    ));
    assert!(w.borrow().file.is_some());

    let w = world(true, 1);
    w.borrow_mut().hung = true;
    put_file(&w, false);
    let mut sh = FakeShell::new(&w);
    assert!(matches!(
        restore_from_store(&mut sh, &FakeStore(w.clone())),
        Err(Error::Incomplete(_))
    ));
    assert!(w.borrow().file.is_some());
}

// --- persisted value (what the atomics publish) ---

#[test]
fn persisted_value_follows_the_state_file() {
    let w = world(true, 1);
    let mut g = start(&w);
    assert!(g.persisted_restore_autohide());
    // The user turns auto-hide off: adopted, and persisted unless the write fails.
    w.borrow_mut().autohide = false;
    w.borrow_mut().fail_state_write = true;
    g.check_autohide(1000).unwrap_err();
    assert!(!g.restore_autohide());
    assert!(
        g.persisted_restore_autohide(),
        "the file still says on: the failed write is not published"
    );
    w.borrow_mut().fail_state_write = false;
    g.hide_sweep(5000); // retries the write before any ABM_SETSTATE
    assert!(!g.persisted_restore_autohide());
}

// --- --restore waits for a taskbar (6.6 step 2) ---

fn add_taskbar(w: &W) {
    w.borrow_mut().windows.push(Win {
        tb: Taskbar {
            hwnd: 0x100,
            is_primary: true,
        },
        visible: false,
    });
}

#[test]
fn restore_waits_for_a_taskbar_and_then_restores() {
    let w = world(true, 0);
    put_file(&w, false);
    let clock = std::cell::Cell::new(0u64);
    let mut waits = vec![];
    let r = restore_with_wait(
        &mut FakeShell::new(&w),
        &FakeStore(w.clone()),
        30_000,
        || clock.get(),
        |left| {
            waits.push(left);
            clock.set(clock.get() + 4000);
            add_taskbar(&w); // explorer came back during the wait
            true
        },
    )
    .unwrap();
    assert_eq!(waits, vec![30_000]);
    assert_eq!(
        r,
        RestoreOutcome::Restored {
            autohide: false,
            shown: 1
        }
    );
    assert!(!w.borrow().autohide);
    assert!(w.borrow().windows[0].visible);
    assert!(w.borrow().file.is_none());
}

#[test]
fn restore_gives_up_after_the_timeout_and_keeps_the_file() {
    let w = world(true, 0);
    put_file(&w, false);
    let clock = std::cell::Cell::new(0u64);
    let mut waits = vec![];
    let r = restore_with_wait(
        &mut FakeShell::new(&w),
        &FakeStore(w.clone()),
        30_000,
        || clock.get(),
        |left| {
            waits.push(left);
            clock.set(clock.get() + left); // the whole remaining time passes
            false
        },
    );
    assert!(matches!(r, Err(Error::Incomplete(_))));
    assert_eq!(waits, vec![30_000]);
    assert!(w.borrow().file.is_some());
}

#[test]
fn restore_keeps_waiting_only_for_the_remaining_time() {
    // Wakes without a taskbar (a spurious show event): the next wait gets what is left, never more.
    let w = world(true, 0);
    put_file(&w, false);
    let clock = std::cell::Cell::new(0u64);
    let mut waits = vec![];
    let r = restore_with_wait(
        &mut FakeShell::new(&w),
        &FakeStore(w.clone()),
        30_000,
        || clock.get(),
        |left| {
            waits.push(left);
            clock.set(clock.get() + 20_000);
            true
        },
    );
    assert!(matches!(r, Err(Error::Incomplete(_))));
    assert_eq!(waits, vec![30_000, 10_000]);
}

#[test]
fn restore_does_not_wait_when_a_taskbar_exists_or_there_is_no_file() {
    let w = world(true, 1);
    w.borrow_mut().windows[0].visible = false;
    put_file(&w, false);
    let r = restore_with_wait(
        &mut FakeShell::new(&w),
        &FakeStore(w.clone()),
        30_000,
        || 0,
        |_| panic!("no wait"),
    );
    assert_eq!(
        r.unwrap(),
        RestoreOutcome::Restored {
            autohide: false,
            shown: 1
        }
    );

    // No state file and no taskbar: nothing is hidden, nothing to wait for (6.6 step 3).
    let w = world(true, 0);
    let r = restore_with_wait(
        &mut FakeShell::new(&w),
        &FakeStore(w.clone()),
        30_000,
        || 0,
        |_| panic!("no wait"),
    );
    assert!(matches!(r, Err(Error::Incomplete(_)))); // the no-taskbar error of restore_from_store, immediately
}

// --- the watchdog's restore (6.4) ---

fn watchdog(w: &W, parent: Option<(u32, u64)>) -> Result<WatchdogOutcome> {
    watchdog_restore(
        &mut FakeShell::new(w),
        &FakeStore(w.clone()),
        parent,
        30_000,
        || 0,
        |_| false,
    )
}

#[test]
fn watchdog_restores_the_file_of_the_dead_main_process() {
    // The main process died after adopting "restore off" while the taskbars were hidden and auto-hide forced on.
    let w = world(true, 2);
    for x in &mut w.borrow_mut().windows {
        x.visible = false;
    }
    w.borrow_mut().file = Some(state::serialize(&StateFile {
        pid: 5,
        pid_created: 7,
        restore_autohide: false,
    }));
    let r = watchdog(&w, Some((5, 7))).unwrap();
    assert_eq!(
        r,
        WatchdogOutcome::Restored(RestoreOutcome::Restored {
            autohide: false,
            shown: 2
        })
    );
    assert!(!w.borrow().autohide);
    assert!(w.borrow().windows.iter().all(|x| x.visible));
    assert!(w.borrow().file.is_none());
}

#[test]
fn watchdog_after_a_clean_exit_changes_nothing() {
    let w = world(true, 1);
    w.borrow_mut().windows[0].visible = false;
    assert_eq!(
        watchdog(&w, Some((5, 7))).unwrap(),
        WatchdogOutcome::NoStateFile
    );
    assert!(!w.borrow().windows[0].visible);
    assert!(!take(&w)
        .iter()
        .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::Show(_) | Ev::StateDelete)));
}

#[test]
fn watchdog_leaves_a_newer_instances_file_alone() {
    let w = world(true, 1);
    w.borrow_mut().windows[0].visible = false;
    w.borrow_mut().file = Some(state::serialize(&StateFile {
        pid: 9,
        pid_created: 1,
        restore_autohide: false,
    }));
    assert_eq!(
        watchdog(&w, Some((5, 7))).unwrap(),
        WatchdogOutcome::NotOurs
    );
    assert!(w.borrow().file.is_some());
    assert!(!take(&w)
        .iter()
        .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::Show(_))));
}

#[test]
fn watchdog_waits_for_explorer_when_it_died_with_the_main_process() {
    let w = world(true, 0);
    w.borrow_mut().file = Some(state::serialize(&StateFile {
        pid: 5,
        pid_created: 7,
        restore_autohide: true,
    }));
    let mut waited = false;
    let r = watchdog_restore(
        &mut FakeShell::new(&w),
        &FakeStore(w.clone()),
        Some((5, 7)),
        30_000,
        || 0,
        |_| {
            waited = true;
            add_taskbar(&w);
            true
        },
    );
    assert!(waited);
    assert_eq!(
        r.unwrap(),
        WatchdogOutcome::Restored(RestoreOutcome::Restored {
            autohide: true,
            shown: 1
        })
    );
}

// --- end of session (6.5) ---

#[test]
fn end_session_puts_back_the_value_without_showing_windows_and_deletes_the_file() {
    let w = world(true, 2);
    for x in &mut w.borrow_mut().windows {
        x.visible = false;
    }
    put_file(&w, false);
    let r = end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), false).unwrap();
    assert_eq!(
        r,
        AppBarRestore {
            target: false,
            confirmed: true
        }
    );
    assert!(!w.borrow().autohide);
    assert!(w.borrow().file.is_none());
    let ev = take(&w);
    assert_eq!(
        count(&ev, |e| matches!(e, Ev::GetState)),
        2,
        "read, write, read again to confirm"
    );
    assert!(
        !ev.iter().any(|e| matches!(e, Ev::Show(_))),
        "windows stay hidden at logoff"
    );
    assert!(pos(&ev, &Ev::SetAutohide(false)) < pos(&ev, &Ev::StateDelete));
}

#[test]
fn end_session_keeps_the_file_when_the_second_read_disagrees() {
    let w = world(true, 1);
    put_file(&w, false);
    w.borrow_mut().ignore_set = true; // explorer is going down: the write does not land
    let r = end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), false).unwrap();
    assert_eq!(
        r,
        AppBarRestore {
            target: false,
            confirmed: false
        }
    );
    assert!(w.borrow().file.is_some());
}

#[test]
fn end_session_keeps_the_file_when_the_state_cannot_be_read() {
    // A read that got no answer must not look like "auto-hide off": nothing is written, the file stays.
    let w = world(true, 1);
    put_file(&w, false);
    w.borrow_mut().fail_get = true;
    assert!(matches!(
        end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), false),
        Err(Error::Incomplete(_))
    ));
    assert!(w.borrow().file.is_some());
    assert_eq!(
        count(&w.borrow().events, |e| matches!(
            e,
            Ev::SetAutohide(_) | Ev::StateDelete
        )),
        0
    );
}

#[test]
fn end_session_keeps_the_file_when_the_setstate_send_fails() {
    let w = world(true, 1);
    put_file(&w, false);
    w.borrow_mut().fail_set = true;
    assert!(end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), false).is_err());
    assert!(w.borrow().file.is_some());
    assert!(w.borrow().autohide);
}

#[test]
fn end_session_keeps_the_file_when_the_confirming_read_fails() {
    // The write lands but the second read gets no answer: not confirmed, file kept.
    // A shell whose reads fail from the second one on models it.
    let w2 = world(true, 1);
    put_file(&w2, false);
    struct FailSecondRead(FakeShell, std::cell::Cell<u32>);
    impl Shell for FailSecondRead {
        fn taskbars(&mut self) -> &[Taskbar] {
            self.0.taskbars()
        }
        fn invalidate(&mut self) {}
        fn is_visible(&self, t: &Taskbar) -> bool {
            self.0.is_visible(t)
        }
        fn is_hung(&self, t: &Taskbar) -> bool {
            self.0.is_hung(t)
        }
        fn autohide(&self) -> Option<bool> {
            self.1.set(self.1.get() + 1);
            if self.1.get() > 1 {
                None
            } else {
                self.0.autohide()
            }
        }
        fn set_autohide(&self, on: bool) -> Result<()> {
            self.0.set_autohide(on)
        }
        fn hide_async(&self, t: &Taskbar) -> Result<()> {
            self.0.hide_async(t)
        }
        fn show_async(&self, t: &Taskbar) -> Result<()> {
            self.0.show_async(t)
        }
        fn taskbar_is_foreground(&self) -> bool {
            false
        }
        fn move_focus_to_desktop(&self) -> Result<()> {
            Ok(())
        }
        fn focus_taskbar(&self, _point: Option<crate::reveal::Point>) -> Result<()> {
            Ok(())
        }
        fn foreground_surface(&self) -> crate::reveal::Surface {
            crate::reveal::Surface::Ignored
        }
    }
    let mut s = FailSecondRead(FakeShell::new(&w2), std::cell::Cell::new(0));
    let r = end_session_restore(&mut s, &FakeStore(w2.clone()), false).unwrap();
    assert_eq!(
        r,
        AppBarRestore {
            target: false,
            confirmed: false
        }
    );
    assert!(w2.borrow().file.is_some());
}

#[test]
fn a_failed_read_adopts_nothing_and_a_failed_start_read_starts_no_guard() {
    let w = world(true, 1);
    let mut g = start(&w);
    take(&w);
    w.borrow_mut().autohide = false;
    w.borrow_mut().fail_get = true;
    assert!(g.check_autohide(10_000).unwrap().is_none());
    assert!(g.restore_autohide(), "no adoption from a read that failed");

    let w = world(false, 1);
    w.borrow_mut().fail_get = true;
    let r = Guard::start(
        FakeShell::new(&w),
        FakeStore(w.clone()),
        Timings::default(),
        ME,
        |_| None,
    );
    assert!(
        matches!(r, Ok(Started::NoAnswer)),
        "a taskbar with no answer is not 'no taskbar'"
    );
    assert!(w.borrow().file.is_none());
}

#[test]
fn restore_with_an_unanswered_get_state_keeps_the_file_and_shows_the_windows() {
    // Guard::restore
    let w = world(false, 2);
    let mut g = start(&w); // restore value: off
    w.borrow_mut().fail_get = true;
    for win in &mut w.borrow_mut().windows {
        win.visible = false;
    }
    assert!(matches!(g.restore(), Err(Error::Incomplete(_))));
    assert!(
        w.borrow().file.is_some(),
        "no ABM_GETSTATE answer: the file stays"
    );
    assert!(
        w.borrow().windows.iter().all(|x| x.visible),
        "the windows are shown either way"
    );

    // restore_taskbars: the report says why
    let w = world(true, 1);
    w.borrow_mut().fail_get = true;
    w.borrow_mut().windows[0].visible = false;
    let report = restore_taskbars(&mut FakeShell::new(&w), Some(false));
    assert!(report.autohide_unread && !report.autohide_failed && !report.complete());
    assert_eq!(report.autohide_set, None);
    assert!(w.borrow().windows[0].visible);

    // restore_from_store
    put_file(&w, false);
    let r = restore_from_store(&mut FakeShell::new(&w), &FakeStore(w.clone()));
    assert!(matches!(r, Err(Error::Incomplete(m)) if m.contains("ABM_GETSTATE")));
    assert!(w.borrow().file.is_some());

    // With the answer back, the same restore completes and deletes the file.
    w.borrow_mut().fail_get = false;
    assert!(restore_from_store(&mut FakeShell::new(&w), &FakeStore(w.clone())).is_ok());
    assert!(w.borrow().file.is_none());
    assert!(!w.borrow().autohide);

    // No state file: the auto-hide part is not asked for, so an unanswered read is no failure.
    let w = world(true, 1);
    w.borrow_mut().fail_get = true;
    assert!(restore_taskbars(&mut FakeShell::new(&w), None).complete());
}

#[test]
fn end_session_applies_the_restore_rule_and_skips_a_matching_state() {
    // Original on, nobody changed it: nothing to write, the file goes.
    let w = world(true, 1);
    put_file(&w, true);
    let r = end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), true).unwrap();
    assert_eq!(
        r,
        AppBarRestore {
            target: true,
            confirmed: true
        }
    );
    assert_eq!(
        count(&w.borrow().events, |e| matches!(e, Ev::SetAutohide(_))),
        0
    );
    assert!(w.borrow().file.is_none());

    // Original on, the user turned it off and no trigger reported it: off wins.
    let w = world(false, 1);
    put_file(&w, true);
    let r = end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), true).unwrap();
    assert!(!r.target);
    assert_eq!(
        count(&w.borrow().events, |e| matches!(e, Ev::SetAutohide(_))),
        0
    );
}

#[test]
fn end_session_with_a_hung_or_missing_taskbar_keeps_the_file() {
    let w = world(true, 1);
    w.borrow_mut().hung = true;
    put_file(&w, false);
    assert!(matches!(
        end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), false),
        Err(Error::Incomplete(_))
    ));
    assert!(w.borrow().file.is_some());
    assert_eq!(
        count(&w.borrow().events, |e| matches!(e, Ev::SetAutohide(_))),
        0
    );

    let w = world(true, 0);
    put_file(&w, false);
    assert!(matches!(
        end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), false),
        Err(Error::Incomplete(_))
    ));
    assert!(w.borrow().file.is_some());
}

// --- retry of an incomplete restore (a retired guard) ---

/// A guard (ME) whose restore was incomplete: auto-hide on, original off, windows shown again, file kept.
fn retired_guard(w: &W) -> Box<Guard<FakeShell, FakeStore>> {
    let mut g = start(w); // file: ME, restore off
    take(w);
    w.borrow_mut().fail_get = true;
    assert!(g.restore().is_err());
    w.borrow_mut().fail_get = false;
    take(w);
    g
}

#[test]
fn a_restore_retry_with_the_file_gone_sends_nothing() {
    // `--restore` finished meanwhile and the user then turned auto-hide on in Settings.
    let w = world(false, 1);
    let mut g = retired_guard(&w);
    w.borrow_mut().file = None;
    w.borrow_mut().autohide = true;
    assert_eq!(
        g.retry_restore().unwrap(),
        RetryOutcome::Skipped(StateClaim::Gone)
    );
    assert!(take(&w).is_empty(), "no GET, no SET, no delete");
    assert!(w.borrow().autohide, "the user's choice stands");
}

#[test]
fn a_restore_retry_with_another_owner_sends_nothing() {
    let w = world(false, 1);
    let mut g = retired_guard(&w);
    w.borrow_mut().autohide = true;
    for text in [
        state::serialize(&StateFile {
            pid: ME.pid + 1,
            pid_created: ME.created,
            restore_autohide: false,
        }),
        state::serialize(&StateFile {
            pid: ME.pid,
            pid_created: ME.created + 1,
            restore_autohide: false,
        }),
    ] {
        w.borrow_mut().file = Some(text.clone());
        assert_eq!(
            g.retry_restore().unwrap(),
            RetryOutcome::Skipped(StateClaim::Other),
            "{text:?}"
        );
        assert!(take(&w).is_empty());
    }
    assert!(w.borrow().autohide);
    assert!(
        w.borrow().file.is_some(),
        "someone else's file is left alone"
    );
}

#[test]
fn a_restore_retry_with_a_junk_file_restores_with_the_value_in_memory_and_keeps_the_file() {
    // Writes are temp file plus rename: junk is corruption, not another owner.
    let w = world(false, 1);
    let mut g = retired_guard(&w);
    w.borrow_mut().autohide = true;
    w.borrow_mut().file = Some("junk".into());
    let RetryOutcome::RestoredFileKept(report) = g.retry_restore().unwrap() else {
        panic!("expected a kept file")
    };
    assert!(report.complete());
    assert!(!w.borrow().autohide, "the value in memory went back");
    assert_eq!(
        w.borrow().file.as_deref(),
        Some("junk"),
        "the file stays for the watchdog"
    );
    let ev = take(&w);
    assert!(ev.contains(&Ev::SetAutohide(false)));
    assert!(!ev.contains(&Ev::StateDelete));
}

#[test]
fn a_restore_retry_with_a_junk_file_that_does_not_complete_is_an_error() {
    let w = world(false, 1);
    let mut g = retired_guard(&w);
    w.borrow_mut().file = Some("junk".into());
    w.borrow_mut().fail_get = true;
    assert!(
        g.retry_restore().is_err(),
        "the caller gives the claim back and retries later"
    );
    assert!(w.borrow().file.is_some());
}

#[test]
fn a_restore_retry_with_our_file_restores_and_deletes_it() {
    let w = world(false, 1);
    let mut g = retired_guard(&w);
    w.borrow_mut().autohide = true; // a failed first attempt left it on
    let RetryOutcome::Restored(report) = g.retry_restore().unwrap() else {
        panic!("expected a restore")
    };
    assert!(report.complete());
    assert!(!w.borrow().autohide);
    assert!(w.borrow().file.is_none());
    assert!(take(&w).contains(&Ev::SetAutohide(false)));
}

/// A store whose next `fails` reads error out (a sharing lock); readable at start.
struct Locked(W, std::cell::Cell<u32>);
impl StateStore for Locked {
    fn read(&self) -> Result<Option<String>> {
        if self.1.get() > 0 {
            self.1.set(self.1.get() - 1);
            return Err(Error::StateFile("locked".into()));
        }
        FakeStore(self.0.clone()).read()
    }
    fn write(&self, s: &StateFile) -> Result<()> {
        FakeStore(self.0.clone()).write(s)
    }
    fn delete(&self) -> Result<()> {
        FakeStore(self.0.clone()).delete()
    }
}

fn locked_guard(w: &W, fails: u32) -> Guard<FakeShell, Locked> {
    let store = Locked(w.clone(), std::cell::Cell::new(0));
    let Ok(Started::Guard(g)) =
        Guard::start(FakeShell::new(w), store, Timings::default(), ME, |_| None)
    else {
        panic!("expected a guard")
    };
    w.borrow_mut().autohide = true; // a failed first attempt left it on
    g.store.1.set(fails);
    take(w);
    *g
}

#[test]
fn a_restore_retry_with_a_brief_read_error_restores_then_deletes_our_file() {
    // The first read fails (antivirus), the read after the restore works: the file is ours and goes.
    let w = world(false, 1);
    let mut g = locked_guard(&w, 1);
    let RetryOutcome::Restored(report) = g.retry_restore().unwrap() else {
        panic!("expected a full restore")
    };
    assert!(report.complete());
    let ev = take(&w);
    assert!(ev.contains(&Ev::SetAutohide(false)));
    assert!(ev.contains(&Ev::StateDelete));
    assert!(
        w.borrow().file.is_none(),
        "no old value left for the watchdog or the next start"
    );
}

#[test]
fn a_restore_retry_with_a_brief_read_error_leaves_a_gone_or_foreign_file() {
    let foreign = state::serialize(&StateFile {
        pid: ME.pid + 1,
        pid_created: ME.created,
        restore_autohide: false,
    });
    for file in [None, Some(foreign)] {
        let w = world(false, 1);
        let mut g = locked_guard(&w, 1);
        w.borrow_mut().file = file.clone();
        assert!(matches!(g.retry_restore(), Ok(RetryOutcome::Restored(_))));
        assert!(!take(&w).contains(&Ev::StateDelete));
        assert_eq!(w.borrow().file, file);
    }
}

#[test]
fn a_restore_retry_that_cannot_read_the_file_twice_is_an_error_and_keeps_it() {
    let w = world(false, 1);
    let mut g = locked_guard(&w, 2);
    assert!(
        g.retry_restore().is_err(),
        "the caller gives the claim back and retries later"
    );
    let ev = take(&w);
    assert!(ev.contains(&Ev::SetAutohide(false)));
    assert!(
        !ev.contains(&Ev::StateDelete),
        "an unreadable file is not deleted blind"
    );
    assert!(w.borrow().file.is_some());
}

#[test]
fn show_hidden_taskbars_shows_windows_and_sends_no_app_bar_message() {
    let w = world(true, 2);
    let mut g = start(&w);
    for x in &mut w.borrow_mut().windows {
        x.visible = false;
    }
    take(&w);
    let report = g.show_hidden_taskbars();
    assert_eq!(report.shown, 2);
    let ev = take(&w);
    assert_eq!(ev, [Ev::Show(0x100), Ev::Show(0x101)]);
    assert!(w.borrow().file.is_some(), "the file stays");
}

#[test]
fn state_claim_tells_gone_ours_and_other_apart() {
    let ours = state::serialize(&StateFile {
        pid: ME.pid,
        pid_created: ME.created,
        restore_autohide: true,
    });
    assert_eq!(state_claim(None, ME), StateClaim::Gone);
    assert_eq!(state_claim(Some(&ours), ME), StateClaim::Ours);
    assert_eq!(
        state_claim(
            Some(&ours),
            Identity {
                pid: ME.pid,
                created: ME.created + 1
            }
        ),
        StateClaim::Other
    );
    assert_eq!(state_claim(Some("junk"), ME), StateClaim::Unknown);
}

#[test]
fn end_session_for_a_restart_manager_close_shows_the_windows_first() {
    // close_app: the session goes on, so the hidden taskbar windows come back; the app-bar part runs as at logoff.
    let w = world(true, 2);
    for x in &mut w.borrow_mut().windows {
        x.visible = false;
    }
    put_file(&w, false);
    let r = end_session_job(
        &mut FakeShell::new(&w),
        &FakeStore(w.clone()),
        Some(FILE_OWNER),
        false,
        true,
    )
    .unwrap();
    assert_eq!(
        r,
        EndSession::Restored(AppBarRestore {
            target: false,
            confirmed: true
        })
    );
    assert!(w.borrow().windows.iter().all(|x| x.visible));
    let ev = take(&w);
    assert_eq!(count(&ev, |e| matches!(e, Ev::Show(_))), 2);
    assert!(
        pos(&ev, &Ev::Show(0x101)) < pos(&ev, &Ev::GetState),
        "the cheap, non-blocking part comes first"
    );
    assert!(pos(&ev, &Ev::SetAutohide(false)) < pos(&ev, &Ev::StateDelete));

    // A real logoff: windows stay as they are.
    let w = world(true, 1);
    w.borrow_mut().windows[0].visible = false;
    put_file(&w, false);
    end_session_job(
        &mut FakeShell::new(&w),
        &FakeStore(w.clone()),
        Some(FILE_OWNER),
        false,
        false,
    )
    .unwrap();
    assert!(!take(&w).iter().any(|e| matches!(e, Ev::Show(_))));
}

/// The identity `put_file` writes.
const FILE_OWNER: Identity = Identity { pid: 5, created: 7 };

#[test]
fn end_session_skips_the_app_bar_part_when_the_file_is_gone_or_another_owners() {
    // A retired guard gave its claim back; the user (or a new instance) changed things since.
    for text in [
        None,
        Some(state::serialize(&StateFile {
            pid: 6,
            pid_created: 7,
            restore_autohide: false,
        })),
        Some(state::serialize(&StateFile {
            pid: 5,
            pid_created: 8,
            restore_autohide: false,
        })),
    ] {
        let w = world(true, 1);
        w.borrow_mut().file = text.clone();
        let r = end_session_job(
            &mut FakeShell::new(&w),
            &FakeStore(w.clone()),
            Some(FILE_OWNER),
            false,
            false,
        )
        .unwrap();
        let claim = if text.is_none() {
            StateClaim::Gone
        } else {
            StateClaim::Other
        };
        assert_eq!(r, EndSession::Skipped(claim), "{text:?}");
        assert!(w.borrow().autohide, "the user's choice stands");
        assert_eq!(w.borrow().file, text, "the other owner's file stays");
        let ev = take(&w);
        assert!(
            !ev.iter()
                .any(|e| matches!(e, Ev::GetState | Ev::SetAutohide(_) | Ev::StateDelete)),
            "{ev:?}"
        );
    }
}

#[test]
fn end_session_for_a_restart_manager_close_still_shows_the_windows_when_the_file_is_not_ours() {
    let w = world(true, 1);
    w.borrow_mut().windows[0].visible = false;
    let r = end_session_job(
        &mut FakeShell::new(&w),
        &FakeStore(w.clone()),
        Some(FILE_OWNER),
        false,
        true,
    )
    .unwrap();
    assert_eq!(r, EndSession::Skipped(StateClaim::Gone));
    assert!(w.borrow().windows[0].visible);
}

#[test]
fn end_session_with_an_unreadable_or_junk_file_restores_and_keeps_the_file() {
    // Junk: corruption, not another owner.
    let w = world(true, 1);
    w.borrow_mut().file = Some("junk".into());
    let r = end_session_job(
        &mut FakeShell::new(&w),
        &FakeStore(w.clone()),
        Some(FILE_OWNER),
        false,
        false,
    )
    .unwrap();
    assert_eq!(
        r,
        EndSession::RestoredFileKept(AppBarRestore {
            target: false,
            confirmed: true
        })
    );
    assert!(!w.borrow().autohide);
    assert_eq!(w.borrow().file.as_deref(), Some("junk"));
    assert!(!take(&w).contains(&Ev::StateDelete));

    // No identity to compare with: the file is not ours to delete either.
    let w = world(true, 1);
    put_file(&w, false);
    let r = end_session_job(
        &mut FakeShell::new(&w),
        &FakeStore(w.clone()),
        None,
        false,
        false,
    )
    .unwrap();
    assert!(matches!(r, EndSession::RestoredFileKept(_)));
    assert!(w.borrow().file.is_some());

    // A read error.
    struct Unreadable(W);
    impl StateStore for Unreadable {
        fn read(&self) -> Result<Option<String>> {
            Err(Error::StateFile("locked".into()))
        }
        fn write(&self, s: &StateFile) -> Result<()> {
            FakeStore(self.0.clone()).write(s)
        }
        fn delete(&self) -> Result<()> {
            FakeStore(self.0.clone()).delete()
        }
    }
    let w = world(true, 1);
    put_file(&w, false);
    let r = end_session_job(
        &mut FakeShell::new(&w),
        &Unreadable(w.clone()),
        Some(FILE_OWNER),
        false,
        false,
    )
    .unwrap();
    assert!(matches!(r, EndSession::RestoredFileKept(_)));
    assert!(!w.borrow().autohide);
    assert!(w.borrow().file.is_some());
}

// --- FileStore ---

#[test]
fn file_store_round_trip_atomic_and_idempotent_delete() {
    let dir = std::env::temp_dir().join(format!("dbb-taskbar-test-{}", std::process::id()));
    let store = FileStore::new(dir.join("sub").join("taskbar-state.txt"));
    assert_eq!(store.read().unwrap(), None);
    let a = StateFile {
        pid: 1,
        pid_created: 2,
        restore_autohide: true,
    };
    store.write(&a).unwrap();
    store
        .write(&StateFile {
            restore_autohide: false,
            ..a
        })
        .unwrap(); // replaces
    assert!(
        !state::parse(&store.read().unwrap().unwrap())
            .unwrap()
            .restore_autohide
    );
    assert!(!store.path().with_extension("txt.tmp").exists());
    store.delete().unwrap();
    store.delete().unwrap();
    assert_eq!(store.read().unwrap(), None);
    let _ = std::fs::remove_dir_all(dir);
}
