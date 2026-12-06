use super::*;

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
