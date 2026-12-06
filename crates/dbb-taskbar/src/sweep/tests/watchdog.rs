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

fn file_of(pid: u32, restore: bool) -> String {
    state::serialize(&StateFile {
        pid,
        pid_created: 7,
        restore_autohide: restore,
    })
}

#[test]
fn watchdog_rereads_the_file_after_the_wait_and_leaves_a_new_guards_file_alone() {
    // Explorer is down; while the watchdog waits for it, a new guard starts and writes its own state file.
    let w = world(true, 0);
    w.borrow_mut().file = Some(file_of(5, false));
    let r = watchdog_restore(
        &mut FakeShell::new(&w),
        &FakeStore(w.clone()),
        Some((5, 7)),
        30_000,
        || 0,
        |_| {
            w.borrow_mut().file = Some(file_of(9, true));
            add_taskbar(&w);
            true
        },
    );
    assert_eq!(r.unwrap(), WatchdogOutcome::NotOurs);
    assert_eq!(
        w.borrow().file,
        Some(file_of(9, true)),
        "the new file stays"
    );
    assert!(!w.borrow().windows[0].visible, "nothing shown");
    assert!(!take(&w)
        .iter()
        .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::Show(_) | Ev::StateDelete)));
}

#[test]
fn watchdog_does_nothing_when_the_file_vanishes_during_the_wait() {
    let w = world(true, 0);
    w.borrow_mut().file = Some(file_of(5, false));
    let r = watchdog_restore(
        &mut FakeShell::new(&w),
        &FakeStore(w.clone()),
        Some((5, 7)),
        30_000,
        || 0,
        |_| {
            w.borrow_mut().file = None; // `dbb --restore` finished the job
            add_taskbar(&w);
            true
        },
    );
    assert_eq!(r.unwrap(), WatchdogOutcome::NoStateFile);
    assert!(!take(&w)
        .iter()
        .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::Show(_))));
}

/// A store whose file turns into a new guard's at read number `flip_at`.
struct FlipStore {
    inner: FakeStore,
    reads: std::cell::Cell<u32>,
    flip_at: u32,
}

impl StateStore for FlipStore {
    fn read(&self) -> Result<Option<String>> {
        self.reads.set(self.reads.get() + 1);
        if self.reads.get() == self.flip_at {
            self.inner.0.borrow_mut().file = Some(file_of(9, true));
        }
        self.inner.read()
    }
    fn write(&self, s: &StateFile) -> Result<()> {
        self.inner.write(s)
    }
    fn delete(&self) -> Result<()> {
        self.inner.delete()
    }
}

#[test]
fn watchdog_does_not_delete_a_file_that_changed_owner_during_the_restore() {
    let w = world(true, 1);
    w.borrow_mut().windows[0].visible = false;
    w.borrow_mut().file = Some(file_of(5, false));
    // Reads: 1 before the wait, 2 after it, 3 just before the delete.
    let store = FlipStore {
        inner: FakeStore(w.clone()),
        reads: std::cell::Cell::new(0),
        flip_at: 3,
    };
    let r = watchdog_restore(
        &mut FakeShell::new(&w),
        &store,
        Some((5, 7)),
        30_000,
        || 0,
        |_| panic!("a taskbar exists: no wait"),
    );
    assert!(matches!(r.unwrap(), WatchdogOutcome::Restored(_)));
    assert!(w.borrow().windows[0].visible, "the old guard's restore ran");
    assert!(!take(&w).iter().any(|e| matches!(e, Ev::StateDelete)));
    assert_eq!(w.borrow().file, Some(file_of(9, true)));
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
