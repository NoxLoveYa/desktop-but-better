use super::*;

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
