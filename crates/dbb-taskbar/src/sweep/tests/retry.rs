use super::*;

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
