use super::*;

fn threads(ours: u32, front: u32, target: u32) -> Threads {
    Threads {
        ours,
        front,
        front_hung: false,
        front_fullscreen: false,
        target,
        target_hung: false,
        target_fullscreen: false,
    }
}

#[test]
fn attaching_needs_another_thread_in_front() {
    assert!(needs_attach(7, 3), "another program's thread is in front");
    assert!(
        !needs_attach(3, 3),
        "our own thread is in front: nothing to join"
    );
    assert!(!needs_attach(0, 3), "no foreground window: nothing to join");
}

#[test]
fn with_our_own_window_in_front_the_raise_joins_the_target() {
    // The overlay holds the foreground: its thread is ours, so the only thread left to join is the target's.
    assert_eq!(attach_plan(&threads(3, 3, 9)), [Join::Target(9)]);
    // No foreground window at all (in transition): the same.
    assert_eq!(attach_plan(&threads(3, 0, 9)), [Join::Target(9)]);
}

#[test]
fn with_another_program_in_front_the_raise_joins_its_thread_first_then_the_target() {
    assert_eq!(
        attach_plan(&threads(3, 7, 9)),
        [Join::Front(7), Join::Target(9)]
    );
    // The target's own thread is the one in front: one join covers both.
    assert_eq!(attach_plan(&threads(3, 9, 9)), [Join::Front(9)]);
}

#[test]
fn a_fullscreen_app_in_front_is_never_joined_only_the_target() {
    let mut t = threads(3, 7, 9);
    t.front_fullscreen = true;
    assert_eq!(attach_plan(&t), [Join::Target(9)]);
    // The target is the fullscreen app itself: nothing to join at all.
    let mut same = threads(3, 9, 9);
    same.front_fullscreen = true;
    assert!(attach_plan(&same).is_empty());
    // Not fullscreen: the front thread is joined first, as before.
    assert_eq!(
        attach_plan(&threads(3, 7, 9)),
        [Join::Front(7), Join::Target(9)]
    );
}

#[test]
fn a_fullscreen_app_in_front_never_gets_a_front_join_even_with_a_hung_or_our_own_target() {
    let mut t = threads(3, 7, 3);
    t.front_fullscreen = true;
    assert!(attach_plan(&t).is_empty());
    t.target = 9;
    t.target_hung = true;
    assert!(attach_plan(&t).is_empty());
}

#[test]
fn a_fullscreen_target_is_never_joined() {
    // Our overlay in front, another program in front, a front of the target's own thread: the target is never joined.
    for (front, target) in [(3, 9), (7, 9), (0, 9)] {
        let mut t = threads(3, front, target);
        t.target_fullscreen = true;
        assert!(
            !attach_plan(&t).contains(&Join::Target(target)),
            "front {front}"
        );
    }
    // The front thread is still joined (a windowed program in front), as before.
    let mut t = threads(3, 7, 9);
    t.target_fullscreen = true;
    assert_eq!(attach_plan(&t), [Join::Front(7)]);
    // Both fullscreen: nothing is joined.
    t.front_fullscreen = true;
    assert!(attach_plan(&t).is_empty());
}

#[test]
fn the_top_is_never_taken_over_a_fullscreen_app_on_the_same_monitor() {
    assert!(covers_fullscreen_front(true, 0x10, 0x10));
    assert!(
        !covers_fullscreen_front(true, 0x10, 0x20),
        "another monitor"
    );
    assert!(
        !covers_fullscreen_front(false, 0x10, 0x10),
        "not fullscreen"
    );
    assert!(
        !covers_fullscreen_front(true, 0, 0),
        "an unknown monitor is not the same one"
    );
}

#[test]
fn a_hung_thread_is_never_joined() {
    let mut t = threads(3, 7, 9);
    t.front_hung = true;
    assert_eq!(
        attach_plan(&t),
        [Join::Target(9)],
        "a hung front is skipped"
    );
    t.target_hung = true;
    assert!(
        attach_plan(&t).is_empty(),
        "a hung target is never raised by joining"
    );
    let mut ours = threads(3, 3, 9);
    ours.target_hung = true;
    assert!(attach_plan(&ours).is_empty());
}

#[test]
fn a_target_on_our_own_thread_or_with_no_thread_has_nothing_to_join() {
    assert!(attach_plan(&threads(3, 3, 3)).is_empty());
    assert!(attach_plan(&threads(3, 3, 0)).is_empty());
    assert_eq!(attach_plan(&threads(3, 7, 3)), [Join::Front(7)]);
}

#[test]
fn the_description_names_every_step() {
    let front = Front {
        hwnd: 0x10,
        pid: 42,
        thread: 7,
        ours: true,
    };
    let raise = Raise {
        way: Way::AttachedTarget,
        before: front,
        front_cloaked_shell: false,
        plain_error: Some(5),
        menu: Some(MenuMode {
            menu: true,
            ..MenuMode::default()
        }),
        attempts: vec![(Join::Target(9), Outcome::Taken)],
        attach_denied: false,
        front_fullscreen: true,
        target_fullscreen: true,
        mask_keys: 1,
        after_mask: Some(false),
        after: Front::default(),
    };
    let s = raise.describe();
    assert!(s.contains("mask key: sent, fg after mask: refused"), "{s}");
    assert!(
        !Raise {
            after_mask: None,
            ..raise.clone()
        }
        .describe()
        .contains("mask"),
        "no key, nothing to say"
    );
    assert!(s.contains("front is a fullscreen app: its thread is not joined"));
    assert!(s.contains("target is a fullscreen app: its thread is not joined"));
    assert!(s.contains("0x10 pid 42 (ours)"), "{s}");
    assert!(s.contains("plain refused (error 5"), "{s}");
    assert!(s.contains("IN MENU MODE"), "{s}");
    assert!(s.contains("attach target thread 9: Taken"), "{s}");
    assert!(s.contains("front after none"), "{s}");
}

#[test]
fn the_description_names_a_closed_shell_window_in_front() {
    let raise = Raise {
        way: Way::Failed,
        before: Front {
            hwnd: 0x370a48,
            pid: 38424,
            thread: 7,
            ours: false,
        },
        front_cloaked_shell: false,
        plain_error: Some(0),
        menu: None,
        attempts: Vec::new(),
        attach_denied: false,
        front_fullscreen: false,
        target_fullscreen: false,
        mask_keys: 0,
        after_mask: None,
        after: Front::default(),
    };
    let quiet = raise.describe();
    assert!(
        !quiet.contains("unlock") && !quiet.contains("cloaked"),
        "{quiet}"
    );
    let closed = Raise {
        front_cloaked_shell: true,
        ..raise
    }
    .describe();
    assert!(
        closed.contains("front is a closed shell window (cloaked); plain refused"),
        "{closed}"
    );
    assert!(!closed.contains("unlock"), "{closed}");
}

#[test]
fn over_a_fullscreen_app_the_mask_key_comes_before_every_attach() {
    let attach = vec![Join::Target(9)];
    assert_eq!(
        rungs(1, true, false, attach.clone()),
        [Rung::MaskKey, Rung::Attach(Join::Target(9))]
    );
    // A fullscreen front is never joined, so the key and the target's thread are all there is.
    let mut t = threads(3, 7, 9);
    t.front_fullscreen = true;
    assert_eq!(
        rungs(2, true, false, attach_plan(&t)),
        [Rung::MaskKey, Rung::Attach(Join::Target(9))]
    );
}

#[test]
fn the_dock_key_is_sent_only_over_a_fullscreen_app_of_another_process() {
    use crate::apps::focus::dock_key;
    let left = dock_key(true).map_or(0, |k| k.left);
    assert_eq!(rungs(left, true, false, Vec::new()), [Rung::MaskKey]);
    assert!(
        rungs(left, false, false, Vec::new()).is_empty(),
        "no fullscreen app in front"
    );
    assert!(
        rungs(left, true, true, Vec::new()).is_empty(),
        "our own window in front"
    );
    let off = dock_key(false).map_or(0, |k| k.left);
    assert!(
        rungs(off, true, false, Vec::new()).is_empty(),
        "the setting is off"
    );
}

#[test]
fn no_key_without_a_pair_left_a_fullscreen_front_of_another_process_or_a_plain_front() {
    let attach = vec![Join::Front(7), Join::Target(9)];
    let joins = [Rung::Attach(Join::Front(7)), Rung::Attach(Join::Target(9))];
    assert_eq!(
        rungs(0, true, false, attach.clone()),
        joins,
        "the setting is off or both pairs are spent"
    );
    assert_eq!(
        rungs(2, false, false, attach.clone()),
        joins,
        "no fullscreen app in front: no key, whoever offers it"
    );
    assert_eq!(
        rungs(2, true, true, attach),
        joins,
        "our own window in front"
    );
    assert!(rungs(2, true, false, Vec::new()) == [Rung::MaskKey]);
    assert!(rungs(0, true, false, Vec::new()).is_empty());
}
