use super::*;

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
