use super::*;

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
