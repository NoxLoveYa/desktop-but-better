use super::*;

fn flags(front: bool, target: bool) -> Flags {
    Flags {
        join_front: front,
        join_target: target,
    }
}

#[test]
fn the_front_thread_comes_first_then_the_target() {
    let v = joins(flags(true, true), 1, (10, false), (20, false));
    assert_eq!(v, vec![("front", 10), ("target", 20)]);
}

#[test]
fn only_what_the_request_allows_is_joined() {
    assert_eq!(
        joins(flags(false, true), 1, (10, false), (20, false)),
        vec![("target", 20)]
    );
    assert_eq!(
        joins(flags(true, false), 1, (10, false), (20, false)),
        vec![("front", 10)]
    );
    assert!(joins(flags(false, false), 1, (10, false), (20, false)).is_empty());
}

#[test]
fn a_hung_thread_is_never_joined() {
    assert_eq!(
        joins(flags(true, true), 1, (10, true), (20, false)),
        vec![("target", 20)]
    );
    assert_eq!(
        joins(flags(true, true), 1, (10, false), (20, true)),
        vec![("front", 10)]
    );
}

#[test]
fn this_thread_and_a_repeated_thread_are_left_out() {
    assert!(joins(flags(true, true), 10, (10, false), (10, false)).is_empty());
    assert_eq!(
        joins(flags(true, true), 1, (10, false), (10, false)),
        vec![("front", 10)]
    );
    assert!(joins(flags(true, true), 1, (0, false), (0, false)).is_empty());
}

#[test]
fn a_handle_that_is_no_window_is_not_usable_and_no_command_touches_it() {
    // No window has this handle: every command answers NotUsable without calling anything on it.
    let mut ops = Ops;
    for c in [
        Command::Activate {
            hwnd: 0x7ffffff0,
            flags: flags(true, true),
            front: 0x1234,
        },
        Command::Minimize { hwnd: 0x7ffffff0 },
        Command::Restore { hwnd: 0x7ffffff0 },
    ] {
        assert_eq!(ops.handle(c).status, Status::NotUsable, "{c:?}");
    }
}

#[test]
fn a_join_needs_the_foreground_window_the_flags_were_judged_on() {
    assert_eq!(front_unchanged(0x1234, 0x1234), Ok(()));
    assert_eq!(
        front_unchanged(0, 0),
        Ok(()),
        "no front window then, none now"
    );
    let why = front_unchanged(0x1234, 0x99).unwrap_err();
    assert!(why.contains("0x1234") && why.contains("0x99"), "{why}");
    assert!(
        front_unchanged(0, 0x99).is_err(),
        "a window appeared in front"
    );
    assert!(
        front_unchanged(0x1234, 0).is_err(),
        "the front window went away"
    );
}

const FRONT: i64 = 0x1234;

#[test]
fn the_foreground_still_the_front_window_keeps_the_joins_and_the_raise() {
    let d = decide(flags(true, true), FRONT, FRONT);
    assert_eq!(d.flags, flags(true, true));
    assert!(d.raise && !d.front_fullscreen && d.note.is_none());
    assert_eq!(d.judged_on, FRONT);
}

#[test]
fn a_null_foreground_joins_only_the_target_and_still_raises() {
    // The report of 2026-12-07: dbb-shell named a front window, the helper read NULL.
    let d = decide(flags(true, true), FRONT, 0);
    assert_eq!(d.flags, flags(false, true), "no front thread to join");
    assert!(
        d.raise,
        "nothing is in front that a fullscreen rule is about"
    );
    assert_eq!(d.judged_on, 0, "later joins need it to stay NULL");
    assert!(d.note.unwrap().contains("NULL"));
}

#[test]
fn a_null_foreground_after_a_fullscreen_front_joins_the_target_and_raises_only_to_another_monitor()
{
    let d = decide(flags(false, true), FRONT, 0);
    assert_eq!(d.flags, flags(false, true));
    assert!(d.front_fullscreen && d.raise);
    assert!(raise_gate(&d, false, 0, 1, &[1]).is_err(), "same monitor");
    assert!(raise_gate(&d, false, 0, 1, &[2]).is_ok());
}

#[test]
fn another_foreground_window_than_the_judged_one_joins_and_raises_nothing() {
    for now in [0x99, -0x1000] {
        let d = decide(flags(true, true), FRONT, now);
        assert_eq!(d.flags, flags(false, false), "{now:#x}");
        assert!(
            !d.raise,
            "{now:#x}: it may be a fullscreen app never judged"
        );
        assert!(d.note.unwrap().contains("changed"));
    }
    // dbb-shell saw none in front, a window is there now.
    let d = decide(flags(false, true), 0, 0x99);
    assert_eq!((d.flags, d.raise), (flags(false, false), false));
}

#[test]
fn a_fullscreen_front_window_still_in_front_never_gets_a_raise_over_its_own_monitor() {
    let d = decide(flags(false, true), FRONT, FRONT);
    assert_eq!(d.flags, flags(false, true));
    assert!(d.front_fullscreen, "no BringWindowToTop either");
    assert!(d.raise);
    for (front_monitor, target_monitor) in [(1, 1), (0, 2), (1, 0), (0, 0)] {
        assert!(
            raise_gate(&d, false, FRONT, front_monitor, &[target_monitor]).is_err(),
            "{front_monitor} {target_monitor}: it would cover the game, or the monitors are unknown"
        );
    }
    assert_eq!(raise_gate(&d, false, FRONT, 1, &[2]), Ok(()));
}

#[test]
fn a_popup_target_over_a_fullscreen_front_needs_both_windows_on_other_known_monitors() {
    let d = decide(flags(false, true), FRONT, FRONT);
    assert_eq!(raise_gate(&d, false, FRONT, 1, &[2, 3]), Ok(()));
    for monitors in [[2, 1], [1, 2], [2, 0], [0, 2]] {
        assert!(
            raise_gate(&d, false, FRONT, 1, &monitors).is_err(),
            "{monitors:?}: the owner window or the popup would cover the game, or is unknown"
        );
    }
}

#[test]
fn a_hung_window_or_popup_gets_no_raise() {
    assert_eq!(raise_hung_gate(false, false), Ok(()));
    for (w, target) in [(true, false), (false, true), (true, true)] {
        let why = raise_hung_gate(w, target).unwrap_err();
        assert_eq!(why, "target hung", "{w} {target}");
    }
}

#[test]
fn a_front_join_only_request_says_the_target_is_not_joined() {
    let d = decide(flags(true, false), FRONT, FRONT);
    assert_eq!(d.flags, flags(true, false));
    assert!(d.raise && !d.front_fullscreen);
    assert!(d.note.unwrap().contains("target thread not joined"));
}

#[test]
fn no_front_window_then_and_none_now_joins_the_target_and_raises() {
    let d = decide(flags(false, true), 0, 0);
    assert_eq!(d.flags, flags(false, true));
    assert!(d.raise && !d.front_fullscreen);
}

#[test]
fn no_join_allowed_calls_nothing_whatever_the_foreground_is() {
    // `attach` off in dbb-shell (other input since the click), or a fullscreen front and target: the request names no front.
    for now in [0, 0x99, FRONT] {
        let d = decide(flags(false, false), 0, now);
        assert_eq!(d.flags, flags(false, false), "{now:#x}");
        assert!(!d.raise, "{now:#x}");
        assert!(d.note.is_some());
    }
}

#[test]
fn a_front_join_is_never_in_the_decision_when_the_front_changed_or_is_null() {
    for now in [0, 0x99] {
        assert!(!decide(flags(true, true), FRONT, now).flags.join_front);
    }
}

const REFUSED: Result<Attempt, ()> = Ok(Attempt {
    taken: false,
    detach_failed: false,
});

/// Runs the ladder over `plan` with the foreground answers `fg` (one per check, the last repeats) and the attempt results
/// `results` (one per attempt); returns the ladder and the attempts made.
fn ladder(
    plan: &[(&'static str, u32)],
    judged_on: i64,
    fg: &[i64],
    results: &[Result<Attempt, ()>],
) -> (Ladder, Vec<(&'static str, u32)>) {
    let mut checks = 0;
    let mut made = Vec::new();
    let l = run_ladder(
        plan,
        judged_on,
        || {
            let v = fg[checks.min(fg.len() - 1)];
            checks += 1;
            v
        },
        |what, thread| {
            made.push((what, thread));
            results[made.len() - 1]
        },
    );
    (l, made)
}

const PLAN: [(&str, u32); 2] = [("front", 10), ("target", 20)];

#[test]
fn a_foreground_that_changed_before_the_first_join_stops_everything() {
    let (l, made) = ladder(&PLAN, FRONT, &[0x99], &[]);
    assert!(made.is_empty(), "no call at all");
    assert!(l.stopped && !l.taken && l.tried == 0);
    assert!(
        l.detail.contains("front thread 10: not joined"),
        "{}",
        l.detail
    );
    assert!(l.detail.contains("0x1234") && l.detail.contains("0x99"));
}

#[test]
fn a_foreground_that_changed_between_two_joins_stops_before_the_second() {
    // Judged on a NULL foreground, the only case where both joins are in a plan.
    let (l, made) = ladder(&PLAN, 0, &[0, 0x99], &[REFUSED]);
    assert_eq!(made, vec![("front", 10)]);
    assert!(l.stopped && !l.taken && l.tried == 1);
    assert!(l.detail.contains("attach front thread 10: refused"));
    assert!(l.detail.contains("target thread 20: not joined"));
}

#[test]
fn joins_all_refused_with_the_foreground_unchanged_leave_the_raise_to_the_gate() {
    let (l, made) = ladder(&PLAN, 0, &[0], &[REFUSED, REFUSED]);
    assert_eq!(made, vec![("front", 10), ("target", 20)]);
    assert!(!l.stopped && !l.taken && l.tried == 2);
    // The foreground changed after the last join: the gate refuses the raise.
    let d = decide(flags(true, true), FRONT, FRONT);
    let why = raise_gate(&d, l.stopped, 0x99, 1, &[2]).unwrap_err();
    assert!(why.contains("changed"), "{why}");
    assert_eq!(raise_gate(&d, l.stopped, FRONT, 1, &[2]), Ok(()));
}

#[test]
fn a_stopped_ladder_never_raises_even_when_the_foreground_is_back() {
    let d = decide(flags(true, true), FRONT, FRONT);
    assert!(raise_gate(&d, true, FRONT, 1, &[2]).is_err());
}

#[test]
fn a_taken_join_ends_the_ladder_and_a_failed_detach_is_logged() {
    let taken = Ok(Attempt {
        taken: true,
        detach_failed: true,
    });
    let (l, made) = ladder(&PLAN, FRONT, &[FRONT], &[taken]);
    assert_eq!(made, vec![("front", 10)]);
    assert!(l.taken && !l.stopped);
    assert!(l.detail.contains("taken (detach failed)"), "{}", l.detail);
}

#[test]
fn the_target_is_joined_only_with_a_null_foreground() {
    assert!(target_join_allowed(0), "nothing holds the foreground");
    assert!(!target_join_allowed(FRONT));
    // Target only, a window in front: skipped, nothing called, no stop.
    let (l, made) = ladder(&[("target", 20)], FRONT, &[FRONT], &[]);
    assert!(made.is_empty() && !l.stopped && l.tried == 0);
    assert!(l
        .detail
        .contains("target join skipped: foreground held by another thread"));
    // Target only, NULL foreground: joined.
    let (_, made) = ladder(&[("target", 20)], 0, &[0], &[REFUSED]);
    assert_eq!(made, vec![("target", 20)]);
    // Front attach not attached (Err), the foreground still held by another thread: the target is not tried.
    let (l, made) = ladder(&PLAN, FRONT, &[FRONT], &[Err(())]);
    assert_eq!(made, vec![("front", 10)]);
    assert!(l.detail.contains("front thread 10: not attached"));
    assert!(l.detail.contains("target join skipped"));
}

#[test]
fn the_raise_gate_needs_the_judged_foreground_and_other_monitors_only_over_a_fullscreen_front() {
    let d = decide(flags(true, true), FRONT, FRONT);
    assert_eq!(
        raise_gate(&d, false, FRONT, 1, &[1]),
        Ok(()),
        "no fullscreen"
    );
    assert!(raise_gate(&d, false, 0x99, 1, &[2]).is_err());
    assert!(
        raise_gate(&d, false, 0, 1, &[2]).is_err(),
        "the front went away"
    );
    let null = decide(flags(true, true), 0, 0);
    assert_eq!(raise_gate(&null, false, 0, 0, &[0]), Ok(()));
    assert!(raise_gate(&null, false, FRONT, 0, &[0]).is_err());
}

#[test]
fn a_topmost_window_stays_topmost() {
    assert!(topmost(WS_EX_TOPMOST.0 | 0x100));
    assert!(!topmost(0x100));
}

#[test]
fn no_path_makes_a_plain_foreground_call() {
    // `SetForegroundWindow` is wrapped once, and the wrapper has one caller: the attached call. A plain call is refused by
    // Windows and flashes the taskbar button of the target (the report of 2026-12-07).
    let src = include_str!("../ops.rs");
    let code: String = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let code = code.split("#[cfg(test)]").next().unwrap();
    assert_eq!(
        code.matches("SetForegroundWindow(").count(),
        1,
        "one call of the API in the whole file"
    );
    assert_eq!(
        code.matches("set_foreground(").count(),
        2,
        "its definition and the attached call"
    );
    assert_eq!(
        code.matches("attached_set(").count(),
        2,
        "its definition and the join loop"
    );
    let at = code.find("fn attached_set").unwrap();
    let call = code.find("let taken = set_foreground(w)").unwrap();
    let attach = code[at..]
        .find("AttachThreadInput(ours, other, true)")
        .unwrap()
        + at;
    assert!(call > attach, "the attach comes before the call");
    // A failed attach returns before the call: the call is never made unattached.
    let early = code[attach..call].find("return Err(())");
    assert!(early.is_some(), "no early return on a failed attach");
}
