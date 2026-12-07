use super::*;

#[test]
fn a_plain_call_that_works_is_all_there_is() {
    let mut os = Fake::new();
    os.plain_works = true;
    let r = run(&mut os, &req());
    assert_eq!(r.way, Way::Plain);
    assert_eq!(r.steps, [Step::Plain { error: None }]);
    assert_eq!(os.calls, ["set_foreground"]);
    assert_eq!(os.attach_calls, 0, "nothing joined, nothing sent");
    assert_eq!(os.pauses, 0);
}

#[test]
fn a_refused_plain_call_attaches_to_the_foreground_thread_even_a_games() {
    let mut os = Fake::new();
    os.attach_works = true;
    os.attached_takes = true;
    let r = run(&mut os, &req());
    assert_eq!(r.way, Way::Attached);
    assert_eq!(
        r.steps,
        [
            Step::Plain { error: Some(5) },
            joined(Join::Front, FRONT_THREAD, Joined::Taken)
        ]
    );
    assert_eq!(
        os.calls,
        [
            "set_foreground",
            "probe",
            "attach 7",
            "to_top",
            "set_foreground",
            "detach 7"
        ],
        "the plain call, then probe, attach, raise, call, detach, in that order"
    );
}

#[test]
fn with_no_other_program_in_front_the_targets_thread_is_joined() {
    for front_thread in [0, OURS] {
        let mut os = Fake::new();
        os.front_thread = front_thread;
        os.attach_works = true;
        os.attached_takes = true;
        let r = run(&mut os, &req());
        assert_eq!(r.way, Way::AttachedTarget, "front thread {front_thread}");
        assert_eq!(
            r.steps.last(),
            Some(&joined(Join::Target, TARGET_THREAD, Joined::Taken))
        );
    }
}

#[test]
fn when_the_attach_fails_the_key_sequence_and_a_plain_call_follow() {
    let mut os = Fake::new();
    os.inject_takes = true;
    let r = run(&mut os, &req());
    assert_eq!(r.way, Way::Injected);
    assert_eq!(
        r.steps,
        [
            Step::Plain { error: Some(5) },
            joined(Join::Front, FRONT_THREAD, Joined::NotAttached),
            Step::Inject {
                alt_held: false,
                sent: true,
                taken: true
            }
        ]
    );
    assert_eq!(
        os.calls,
        [
            "set_foreground",
            "probe",
            "attach 7",
            "inject",
            "set_foreground"
        ]
    );
}

#[test]
fn a_refused_attach_is_followed_by_the_keys_after_a_detach() {
    let mut os = Fake::new();
    os.attach_works = true;
    os.inject_takes = true;
    let r = run(&mut os, &req());
    assert_eq!(r.way, Way::Injected);
    assert_eq!(
        r.steps[1],
        joined(Join::Front, FRONT_THREAD, Joined::Refused(5))
    );
    let detach = os.calls.iter().position(|c| c == "detach 7").unwrap();
    let inject = os.calls.iter().position(|c| c == "inject").unwrap();
    assert!(
        detach < inject,
        "never send keys while attached: {:?}",
        os.calls
    );
}

#[test]
fn when_every_step_fails_the_window_is_only_put_on_top() {
    let mut os = Fake::new();
    let mut r = req();
    r.foreground_to = POPUP;
    let done = run(&mut os, &r);
    assert_eq!(done.way, Way::Raised);
    assert_eq!(done.steps.last(), Some(&Step::Raise { queued: true }));
    assert!(os.calls.contains(&"raise 0x30".to_string()));
    assert!(
        os.calls.contains(&"raise 0x31".to_string()),
        "the dialog too"
    );
    // Without the last resort (a popup of ours) the way is plain failure.
    let mut os = Fake::new();
    let mut r = req();
    r.z_order = false;
    assert_eq!(run(&mut os, &r).way, Way::Failed);
    assert!(!os.calls.iter().any(|c| c.starts_with("raise")));
}

#[test]
fn a_minimised_target_is_restored_before_anything_else() {
    let mut os = Fake::new();
    os.minimized = true;
    os.plain_works = true;
    let r = run(&mut os, &req());
    assert_eq!(r.way, Way::Plain);
    assert_eq!(
        r.steps[0],
        Step::Restore {
            queued: true,
            activate: true
        }
    );
    assert_eq!(os.calls, ["restore", "set_foreground"]);
}

#[test]
fn a_target_that_is_not_entitled_is_shown_without_activation() {
    // Other input since the click: a refused SW_RESTORE would flash the taskbar button.
    let mut os = Fake::new();
    os.minimized = true;
    let mut r = req();
    r.entitled = false;
    let done = run(&mut os, &r);
    assert_eq!(
        done.steps[0],
        Step::Restore {
            queued: true,
            activate: false
        }
    );
    assert_eq!(os.calls, ["show_noactivate", "set_foreground"]);
    assert!(!os.calls.contains(&"restore".to_string()));
}

#[test]
fn the_helper_without_escalate_only_shows_the_window_without_activation() {
    let mut os = Fake::new();
    os.minimized = true;
    os.restore_takes = true;
    let mut r = req();
    r.plain = false;
    r.entitled = false;
    r.z_order = false;
    let done = run(&mut os, &r);
    assert_eq!(os.calls, ["show_noactivate"]);
    assert_eq!(done.way, Way::Failed);
}

#[test]
fn the_last_resort_shows_a_minimised_target_nobody_restored_without_activation() {
    // The restore was refused: the raise shows the window the other way, never with SW_RESTORE.
    let mut os = Fake::new();
    os.minimized = true;
    os.restore_refused = true;
    let done = run(&mut os, &req());
    assert_eq!(done.way, Way::Raised);
    assert_eq!(done.steps.last(), Some(&Step::Raise { queued: false }));
    assert_eq!(
        os.calls.iter().filter(|c| *c == "show_noactivate").count(),
        1
    );
    // A restore that was queued is not followed by a second one (it would un-maximise the restored window).
    let mut os = Fake::new();
    os.minimized = true;
    let done = run(&mut os, &req());
    assert_eq!(done.way, Way::Raised);
    assert!(!os.calls.contains(&"show_noactivate".to_string()));
    assert_eq!(os.calls.iter().filter(|c| *c == "restore").count(), 1);
}

#[test]
fn without_a_plain_call_a_restore_that_brought_the_window_forward_is_enough() {
    let mut os = Fake::new();
    os.minimized = true;
    os.restore_takes = true;
    let mut r = req();
    r.plain = false;
    let done = run(&mut os, &r);
    assert_eq!(done.way, Way::Plain);
    assert_eq!(
        os.calls,
        ["restore"],
        "the helper never calls the plain call"
    );
}

#[test]
fn the_helper_starts_at_the_attach() {
    let mut os = Fake::new();
    os.attach_works = true;
    os.attached_takes = true;
    let mut r = req();
    r.plain = false;
    let done = run(&mut os, &r);
    assert_eq!(done.way, Way::Attached);
    assert_eq!(
        os.calls[..2],
        ["probe", "attach 7"],
        "no plain call before it: {:?}",
        os.calls
    );
}

#[test]
fn a_window_the_shell_already_restored_is_not_restored_again_by_the_helper() {
    // The shell queued the restore (`SW_RESTORE`) before it handed the activation over: the helper asks for none, and
    // even its last resort shows nothing, though the async restore may not have been handled yet (still minimised).
    let mut os = Fake::new();
    os.minimized = true;
    os.attach_works = true;
    os.attached_takes = true;
    let mut r = req();
    r.plain = false;
    r.restore = false;
    let done = run(&mut os, &r);
    assert_eq!(done.way, Way::Attached);
    assert!(!done.steps.iter().any(|s| matches!(s, Step::Restore { .. })));
    assert!(!os.calls.iter().any(|c| c.contains("restore")));
    assert!(!os.calls.contains(&"show_noactivate".to_string()));
    let mut os = Fake::new();
    os.minimized = true;
    let done = run(&mut os, &r);
    assert_eq!(done.way, Way::Raised);
    assert!(
        !os.calls.contains(&"show_noactivate".to_string()),
        "{:?}",
        os.calls
    );
    assert!(!os.calls.contains(&"restore".to_string()));
}
