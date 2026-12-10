use super::tracker::scope_diff;
use super::*;
use std::collections::HashSet;

fn shell(code: u32) -> Action {
    classify(Raw::Shell { code, hwnd: 5 })
}

fn win(event: u32) -> Action {
    classify(Raw::Win { event, hwnd: 5 })
}

#[test]
fn a_maximise_snap_or_monitor_change_asks_the_dock_for_a_foreground_read() {
    assert!(changes_placement(HSHELL_GETMINRECT) && changes_placement(HSHELL_MONITORCHANGED));
    for code in [
        HSHELL_WINDOWCREATED,
        HSHELL_WINDOWDESTROYED,
        HSHELL_WINDOWACTIVATED,
        HSHELL_REDRAW,
        HSHELL_FLASH,
        7,
        0x8010,
    ] {
        assert!(!changes_placement(code), "{code}");
    }
}

#[test]
fn shell_hook_codes_map_to_actions() {
    assert_eq!(shell(HSHELL_WINDOWCREATED), Action::Refresh(5));
    assert_eq!(shell(HSHELL_REDRAW), Action::Refresh(5));
    assert_eq!(shell(HSHELL_WINDOWREPLACED), Action::Refresh(5));
    assert_eq!(shell(HSHELL_WINDOWREPLACING), Action::Refresh(5));
    assert_eq!(shell(HSHELL_WINDOWDESTROYED), Action::Destroyed(5));
    assert_eq!(shell(HSHELL_WINDOWACTIVATED), Action::Activated(5));
    assert_eq!(shell(HSHELL_RUDEAPPACTIVATED), Action::Activated(5));
    assert_eq!(shell(HSHELL_FLASH), Action::Flash(5));
    assert_eq!(shell(HSHELL_MONITORCHANGED), Action::Monitor(5));
    // The keyboard language: the "window" is the layout handle.
    assert_eq!(shell(HSHELL_LANGUAGE), Action::Language(5));
    // GETMINRECT, TASKMAN, SYSMENU, APPCOMMAND ...
    for code in [5, 7, 9, 12, 0x8010] {
        assert_eq!(shell(code), Action::Ignore, "{code}");
    }
}

#[test]
fn a_layout_handle_is_never_taken_for_a_window_of_the_tracker() {
    let mut s = Shared::default();
    s.push(Raw::Shell {
        code: HSHELL_LANGUAGE,
        hwnd: 0x0409_0409,
    });
    assert!(s.known.is_empty(), "only windows are known");
    s.push(Raw::Shell {
        code: HSHELL_WINDOWCREATED,
        hwnd: 7,
    });
    assert!(s.known.contains(&7));
    assert_eq!(s.queue.len(), 2, "the language message is queued");
}

#[test]
fn win_events_map_to_actions() {
    assert_eq!(win(EVENT_SYSTEM_FOREGROUND), Action::Activated(5));
    assert_eq!(win(EVENT_SYSTEM_MOVESIZEEND), Action::Monitor(5));
    assert_eq!(win(EVENT_SYSTEM_MINIMIZESTART), Action::Minimized(5, true));
    assert_eq!(win(EVENT_SYSTEM_MINIMIZEEND), Action::Minimized(5, false));
    assert_eq!(win(EVENT_OBJECT_DESTROY), Action::Destroyed(5));
    for e in [
        EVENT_OBJECT_SHOW,
        EVENT_OBJECT_HIDE,
        EVENT_OBJECT_CLOAKED,
        EVENT_OBJECT_UNCLOAKED,
    ] {
        assert_eq!(win(e), Action::Refresh(5), "{e:#x}");
    }
    assert_eq!(win(EVENT_OBJECT_NAMECHANGE), Action::Title(5));
    assert_eq!(win(0x800B), Action::Ignore);
}

#[test]
fn every_action_has_its_own_step_name() {
    let all = [
        Action::Refresh(1),
        Action::Destroyed(1),
        Action::Activated(1),
        Action::Flash(1),
        Action::Title(1),
        Action::Monitor(1),
        Action::Minimized(1, true),
        Action::Language(1),
        Action::Ignore,
    ];
    let names: HashSet<&str> = all.iter().map(|a| a.step_name()).collect();
    assert_eq!(names.len(), all.len());
}

#[test]
fn a_hook_range_never_includes_the_noisy_location_change() {
    // EVENT_OBJECT_DESTROY..=EVENT_OBJECT_HIDE is the only object range with more than one event.
    assert!((EVENT_OBJECT_DESTROY..=EVENT_OBJECT_HIDE).all(|e| e != 0x800B && e != 0x8004));
}

#[test]
fn name_hooks_follow_the_front_threads() {
    let (add, remove) = scope_diff(&[(1, 10), (2, 20)], &[(2, 20), (3, 30)]);
    assert_eq!((add, remove), (vec![(1, 10)], vec![(3, 30)]));
    let (add, remove) = scope_diff(&[(1, 10)], &[(1, 10)]);
    assert!(
        add.is_empty() && remove.is_empty(),
        "nothing changed: no hook is touched"
    );
    let (add, remove) = scope_diff(&[], &[(1, 10)]);
    assert_eq!((add, remove), (vec![], vec![(1, 10)]));
}

#[test]
fn a_notification_that_could_not_be_posted_does_not_stay_in_flight() {
    // A window handle that does not exist: `PostMessageW` fails.
    with_shared(|s| {
        *s = Shared {
            notify: Some((0x7E57_0007, 0x8000)),
            ..Shared::default()
        }
    });
    push(Raw::Win {
        event: EVENT_OBJECT_SHOW,
        hwnd: 1,
    });
    assert!(
        !with_shared(|s| s.posted),
        "nobody will answer it: the flag stays clear"
    );
    assert_eq!(
        take_queue().0.len(),
        1,
        "the record is kept for the next turn"
    );
    with_shared(|s| *s = Shared::default());
}

#[test]
fn the_hook_thread_posts_top_level_windows_and_known_ones_only() {
    // A tooltip, a menu or a child window of any app: not top level, never told of: no wake-up.
    for e in [
        EVENT_OBJECT_SHOW,
        EVENT_OBJECT_HIDE,
        EVENT_OBJECT_CLOAKED,
        EVENT_OBJECT_UNCLOAKED,
    ] {
        assert!(!thread::hears(e, false, false), "{e:#x}");
        assert!(thread::hears(e, true, false), "{e:#x}");
        assert!(
            thread::hears(e, false, true),
            "{e:#x}: a window being destroyed has no parent any more"
        );
    }
    // The callback runs after the window is gone: a `Destroy` passes for a window told of before, never for others.
    assert!(!thread::hears(EVENT_OBJECT_DESTROY, false, false));
    assert!(thread::hears(EVENT_OBJECT_DESTROY, false, true));
    for e in [
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_MOVESIZEEND,
        EVENT_SYSTEM_MINIMIZESTART,
        EVENT_SYSTEM_MINIMIZEEND,
    ] {
        assert!(thread::hears(e, false, false), "{e:#x}");
    }
}

#[test]
fn a_destroy_passes_once_for_a_window_the_tracker_was_told_of() {
    with_shared(|s| *s = Shared::default());
    // A child window's show and destroy: nothing is queued.
    assert!(!with_shared(|s| s.hear(EVENT_OBJECT_SHOW, 10, false)));
    assert!(!with_shared(|s| s.hear(EVENT_OBJECT_DESTROY, 10, false)));
    // A top-level window: its show, a shell hook code for another one, then the destroys.
    assert!(with_shared(|s| s.hear(EVENT_OBJECT_SHOW, 20, true)));
    push(Raw::Shell {
        code: HSHELL_WINDOWCREATED,
        hwnd: 30,
    });
    assert!(with_shared(|s| s.hear(EVENT_OBJECT_DESTROY, 20, false)));
    assert!(with_shared(|s| s.hear(EVENT_OBJECT_DESTROY, 30, false)));
    assert!(
        !with_shared(|s| s.hear(EVENT_OBJECT_DESTROY, 20, false)),
        "the window was dropped from the known ones"
    );
    // The shell hook's own destroy drops a window too.
    assert!(with_shared(|s| s.hear(EVENT_OBJECT_SHOW, 40, true)));
    push(Raw::Shell {
        code: HSHELL_WINDOWDESTROYED,
        hwnd: 40,
    });
    assert!(!with_shared(|s| s.hear(EVENT_OBJECT_DESTROY, 40, false)));
    assert_eq!(take_queue().0.len(), 6);
    with_shared(|s| *s = Shared::default());
}

#[test]
fn the_queue_posts_one_notification_and_overflow_asks_for_a_scan() {
    with_shared(|s| *s = Shared::default());
    // No notify target: records are queued, nothing is posted.
    push(Raw::Win {
        event: EVENT_OBJECT_SHOW,
        hwnd: 1,
    });
    push(Raw::Win {
        event: EVENT_OBJECT_SHOW,
        hwnd: 2,
    });
    let (q, overflow) = take_queue();
    assert_eq!(q.len(), 2);
    assert!(!overflow);
    for i in 0..(QUEUE_CAP + 10) {
        push(Raw::Win {
            event: EVENT_OBJECT_SHOW,
            hwnd: i as isize + 1,
        });
    }
    let (q, overflow) = take_queue();
    assert_eq!(q.len(), QUEUE_CAP);
    assert!(overflow);
    assert!(!take_queue().1);
}
