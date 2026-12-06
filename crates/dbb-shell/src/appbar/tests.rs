use super::explorer_cache::IdCache;
use super::explorer_call::{rc_from_words, route, Route};
use super::notice::{is_registered, pos_notice, set_registered, PosNotice};
use super::relayout::RELAYOUT_STEPS_MS;
use super::work_area::WorkAreaCheck;
use super::*;

fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
    Rect {
        left: l,
        top: t,
        right: rr,
        bottom: b,
    }
}

// The wire layout tests live with the encoder (`dbb_taskbar::os::windows::appbar_wire`).

fn id(hwnd: isize, pid: u32) -> Option<ExplorerId> {
    Some(ExplorerId { hwnd, pid })
}

#[test]
fn a_taskbar_created_from_the_same_explorer_keeps_the_registration() {
    let at_new = id(0x30a2c, 0x8ef8);
    assert_eq!(
        on_taskbar_created(true, at_new, id(0x30a2c, 0x8ef8)),
        OnTaskbarCreated::KeepRegistration
    );
}

#[test]
fn a_new_explorer_window_or_process_or_none_forgets_the_bar() {
    let at_new = id(0x30a2c, 0x8ef8);
    assert_eq!(
        on_taskbar_created(true, at_new, id(0x30a2c, 0x1234)),
        OnTaskbarCreated::Forget,
        "new process"
    );
    assert_eq!(
        on_taskbar_created(true, at_new, id(0x77, 0x8ef8)),
        OnTaskbarCreated::Forget,
        "new window"
    );
    assert_eq!(
        on_taskbar_created(true, at_new, None),
        OnTaskbarCreated::Forget,
        "explorer has no taskbar window yet"
    );
    // Never registered, or registered without a known explorer: nothing to keep.
    assert_eq!(
        on_taskbar_created(false, at_new, at_new),
        OnTaskbarCreated::Forget
    );
    assert_eq!(
        on_taskbar_created(true, None, at_new),
        OnTaskbarCreated::Forget
    );
}

#[test]
fn a_kept_registration_drops_only_the_committed_strip() {
    let mut b = AppBar::new(HWND(std::ptr::null_mut()), Edge::Top);
    let strip = r(0, 0, 2560, 37);
    b.registered = true;
    b.registered_with = id(1, 2);
    b.committed = Some(strip);
    b.taskbar_created(id(1, 2));
    assert!(b.is_registered() && b.committed.is_none());
    assert!(
        needs_setpos(b.committed, strip),
        "SETPOS goes out again, without ABM_NEW"
    );
    b.committed = Some(strip);
    b.taskbar_created(id(1, 3));
    assert!(!b.is_registered() && b.registered_with.is_none() && b.committed.is_none());
}

#[test]
fn a_refused_new_is_retried_once_only_when_explorer_is_there_and_answered_in_time() {
    assert_eq!(after_new(1, 10, true), NewStep::Registered);
    assert_eq!(after_new(0, 10, true), NewStep::RemoveAndRetry);
    assert_eq!(
        after_new(0, 10, false),
        NewStep::Refused,
        "explorer has no window"
    );
    assert_eq!(
        after_new(0, u128::from(CALL_TIMEOUT_MS), true),
        NewStep::Refused,
        "a timeout is not a refusal"
    );
    assert_eq!(
        after_new(1, u128::from(CALL_TIMEOUT_MS) + 5, true),
        NewStep::Registered
    );
}

#[test]
fn a_new_that_timed_out_with_explorer_there_is_a_retry_and_a_fast_false_is_a_refusal() {
    let limit = u128::from(CALL_TIMEOUT_MS);
    assert_eq!(new_failure(limit, true), Placed::Retry);
    assert_eq!(new_failure(limit + 50, true), Placed::Retry);
    assert!(new_failure(limit, true).wants_retry());
    assert_eq!(
        new_failure(10, true),
        Placed::NotRegistered,
        "a fast FALSE: the REMOVE+NEW round already ran"
    );
    assert_eq!(
        new_failure(limit, false),
        Placed::NotRegistered,
        "explorer has no window: TaskbarCreated comes"
    );
    // A timeout skips the REMOVE+NEW round (`after_new`), so the failure is returned after one call.
    assert_eq!(after_new(0, limit, true), NewStep::Refused);
}

#[test]
fn a_failed_querypos_gives_no_rectangle() {
    let rc = RECT {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
    };
    assert_eq!(queried(0, rc), None);
    assert_eq!(queried(1, rc), Some(r(0, 0, 2560, 1440)));
    assert!(Placed::Retry.wants_retry() && Placed::ExplorerHung.wants_retry());
    assert!(!Placed::NotRegistered.wants_retry() && !Placed::NoExplorer.wants_retry());
    assert!(!Placed::Strip {
        rect: r(0, 0, 1, 1),
        committed_now: true
    }
    .wants_retry());
}

#[test]
fn no_explorer_window_is_not_a_retry_and_a_hung_one_is() {
    assert_eq!(gate(false, false), Some(Placed::NoExplorer));
    assert_eq!(gate(false, true), Some(Placed::NoExplorer));
    assert_eq!(gate(true, true), Some(Placed::ExplorerHung));
    assert_eq!(gate(true, false), None);
}

#[test]
fn the_relayout_retry_backs_off_then_stops_and_a_success_starts_it_over() {
    use RelayoutStep::{Probe, Retry, Wait};
    let mut b = RelayoutBackoff::default();
    let hwnd = || Some(0x40);
    for ms in [1000, 2000, 4000, 8000, 16_000, 30_000] {
        assert_eq!(
            b.next_step(|| panic!("explorer is not looked up while the ladder runs")),
            Retry(ms)
        );
    }
    assert_eq!(
        b.next_step(hwnd),
        Probe {
            explorer: 0x40,
            generation: 0
        },
        "used up: one probe"
    );
    assert_eq!(b.next_step(|| panic!("one probe at a time")), Wait);
    assert_eq!(b.next_step(hwnd), Wait);
    b.reset();
    assert_eq!(b.next_step(hwnd), Retry(1000));
    assert_eq!(b.next_step(hwnd), Retry(2000));
}

#[test]
fn the_probe_is_armed_once_and_its_answer_starts_the_ladder_over() {
    use RelayoutStep::{Probe, Retry, Wait};
    let mut b = RelayoutBackoff::default();
    for _ in 0..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    // Explorer has no taskbar window: `TaskbarCreated` covers it, nothing is sent or remembered.
    assert_eq!(b.next_step(|| None), Wait);
    assert_eq!(
        b.next_step(|| Some(7)),
        Probe {
            explorer: 7,
            generation: 0
        }
    );
    assert_eq!(b.next_step(|| Some(7)), Wait);
    // An answer that is not for the probe that is out changes nothing.
    assert!(!b.answered(5));
    assert_eq!(b.next_step(|| Some(7)), Wait);
    // Explorer recovered: relayout, ladder reset.
    assert!(b.answered(0));
    assert!(!b.answered(0), "an answer counts once");
    assert_eq!(b.next_step(|| None), Retry(1000));
    // The probe was answered but the calls still fail: the ladder runs once more, then no second probe round.
    for _ in 1..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(b.next_step(|| panic!("no second probe round")), Wait);
    assert_eq!(b.next_step(|| Some(7)), Wait);
    // A layout that went through (or a new explorer) allows one probe round again.
    b.reset();
    for _ in 0..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(
        b.next_step(|| Some(7)),
        Probe {
            explorer: 7,
            generation: 0
        }
    );
}

#[test]
fn a_layout_that_went_through_forgets_a_probe_that_is_still_out() {
    use RelayoutStep::{Probe, Retry};
    let mut b = RelayoutBackoff::default();
    for _ in 0..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(
        b.next_step(|| Some(7)),
        Probe {
            explorer: 7,
            generation: 0
        }
    );
    b.reset();
    assert!(!b.answered(0), "its answer is ignored");
    assert_eq!(b.next_step(|| None), Retry(1000));
}

#[test]
fn a_late_answer_of_a_probe_forgotten_by_a_reset_does_not_count_for_the_next_probe() {
    use RelayoutStep::Probe;
    let mut b = RelayoutBackoff::default();
    for _ in 0..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(
        b.next_step(|| Some(7)),
        Probe {
            explorer: 7,
            generation: 0
        }
    );
    b.reset();
    for _ in 0..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(
        b.next_step(|| Some(7)),
        Probe {
            explorer: 7,
            generation: 1
        },
        "a new generation"
    );
    assert!(!b.answered(0), "the old probe's answer");
    assert!(b.answered(1), "the new probe's own answer");
}

#[test]
fn a_new_explorer_forgets_the_probe_and_ignores_its_late_answer() {
    use RelayoutStep::{Probe, Retry};
    let mut b = RelayoutBackoff::default();
    for _ in 0..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(
        b.next_step(|| Some(7)),
        Probe {
            explorer: 7,
            generation: 0
        }
    );
    b.restart();
    assert!(!b.answered(0), "the old explorer's probe");
    assert_eq!(b.next_step(|| None), Retry(1000));
    for _ in 1..RELAYOUT_STEPS_MS.len() {
        b.next_step(|| None);
    }
    assert_eq!(
        b.next_step(|| Some(9)),
        Probe {
            explorer: 9,
            generation: 1
        }
    );
    // A failed send leaves no probe out: the next stall sends again.
    b.probe_failed();
    assert_eq!(
        b.next_step(|| Some(9)),
        Probe {
            explorer: 9,
            generation: 1
        }
    );
}

#[test]
fn after_one_bar_gets_no_answer_the_rest_of_the_pass_calls_nothing() {
    let mut calls = Vec::new();
    let mut stall = Stall::default();
    for (i, answers) in [true, false, true, true].into_iter().enumerate() {
        stall.run(|| {
            calls.push(i);
            !answers // explorer did not answer the second bar
        });
    }
    assert_eq!(
        calls,
        [0, 1],
        "the third and fourth bar never call explorer"
    );
    assert!(stall.stalled());

    let mut calls = 0;
    let mut ok = Stall::default();
    for _ in 0..3 {
        ok.run(|| {
            calls += 1;
            false
        });
    }
    assert_eq!((calls, ok.stalled()), (3, false));

    // The first layout resumes a stall of an earlier step.
    let mut calls = 0;
    let mut resumed = Stall::new(true);
    resumed.run(|| {
        calls += 1;
        false
    });
    assert_eq!((calls, resumed.stalled()), (0, true));
}

#[test]
fn a_bar_that_does_not_reserve_is_laid_out_even_when_the_pass_stalled() {
    let mut calls = Vec::new();
    let mut stall = Stall::default();
    // (reserves, explorer answered)
    for (i, (reserves, answers)) in [(true, false), (false, true), (true, true), (false, true)]
        .into_iter()
        .enumerate()
    {
        stall.run_for(reserves, || {
            calls.push(i);
            !answers
        });
    }
    assert_eq!(
        calls,
        [0, 1, 3],
        "the reserving bar after the stall waits; the overlay docks are drawn"
    );
    assert!(stall.stalled());

    // A bar that does not reserve does not stall the others, and a resumed stall still lets it through.
    let mut calls = 0;
    let mut stall = Stall::new(true);
    stall.run_for(false, || {
        calls += 1;
        false
    });
    assert_eq!((calls, stall.stalled()), (1, true));
    let mut free = Stall::default();
    free.run_for(false, || false);
    free.run_for(true, || {
        calls += 1;
        false
    });
    assert_eq!((calls, free.stalled()), (2, false));
}

#[test]
fn the_explorer_id_is_looked_up_once_while_its_window_stands() {
    let mut cache = IdCache::new();
    let mut lookups = 0;
    let explorer = id(0x30a2c, 0x8ef8);
    for _ in 0..5 {
        let got = cache.get(
            |_| true,
            || {
                lookups += 1;
                explorer
            },
        );
        assert_eq!(got, explorer);
    }
    assert_eq!(lookups, 1, "four of five calls come from the cache");
}

#[test]
fn a_dead_or_replaced_explorer_window_is_looked_up_again() {
    let old = id(0x30a2c, 0x8ef8);
    let new = id(0x77, 0x1234);
    let mut cache = IdCache::new();
    cache.get(|_| true, || old);
    // The cached window is gone (explorer restarted): the new lookup is kept.
    assert_eq!(cache.get(|_| false, || new), new);
    assert_eq!(
        cache.get(|e| Some(e) == new, || panic!("the new window stands")),
        new
    );
    // Explorer has no window now: nothing is cached, the next call looks again.
    assert_eq!(cache.get(|_| false, || None), None);
    assert_eq!(
        cache.get(|_| panic!("nothing is cached to check"), || old),
        old
    );
}

#[test]
fn taskbar_created_looks_explorer_up_again_even_when_the_cached_window_stands() {
    let mut cache = IdCache::new();
    cache.get(|_| true, || id(1, 2));
    assert_eq!(cache.refresh(|| id(3, 4)), id(3, 4));
    assert_eq!(cache.get(|_| true, || panic!("kept")), id(3, 4));
}

#[test]
fn calls_go_straight_to_explorer_and_shapp_bar_message_is_only_the_fallback() {
    let e = ExplorerId { hwnd: 5, pid: 6 };
    assert_eq!(
        route(Some(e), false),
        Route::Direct(e),
        "no host: bounded too"
    );
    assert_eq!(route(Some(e), true), Route::Direct(e));
    assert_eq!(route(None, false), Route::Shell, "no window of explorer's");
    assert_eq!(
        route(None, true),
        Route::None,
        "SHAppBarMessage would find the tray host's window"
    );
}

#[test]
fn only_a_registered_bar_tells_explorer_where_it_moved() {
    assert_eq!(pos_notice(false), PosNotice::Skip);
    assert_eq!(pos_notice(true), PosNotice::Later);
    // The registry follows the registration, by handle.
    let (a, b) = (0x7a_0001, 0x7a_0002);
    assert!(!is_registered(a));
    set_registered(a, true);
    set_registered(a, true);
    set_registered(b, true);
    assert!(is_registered(a) && is_registered(b));
    set_registered(a, false);
    assert!(!is_registered(a) && is_registered(b), "one entry per bar");
    set_registered(a, false);
    set_registered(b, false);
    assert!(!is_registered(b));
}

#[test]
fn a_bar_that_forgets_or_is_removed_no_longer_notifies() {
    let hwnd = 0x7b_0001;
    let mut bar = AppBar::new(HWND(hwnd as *mut _), Edge::Top);
    set_registered(hwnd, true);
    bar.registered = true;
    bar.forget();
    assert!(!is_registered(hwnd));
    set_registered(hwnd, true);
    bar.remove(); // registered is false: no call, the entry still goes
    assert!(!is_registered(hwnd));
}

#[test]
fn an_answer_that_cannot_be_read_back_is_none() {
    assert_eq!(rc_from_words(None), None);
    let words = [0x28, 1, 2, 1, 0xffff_f600, 0, 0, 28, 0, 0];
    assert_eq!(
        rc_from_words(Some(&words)),
        Some(RECT {
            left: -2560,
            top: 0,
            right: 0,
            bottom: 28
        })
    );
}

#[test]
fn the_work_area_loses_the_strip_when_the_call_reserved() {
    let top = r(0, 0, 2560, 37);
    assert!(strip_reserved(Edge::Top, top, r(0, 37, 2560, 1392)));
    assert!(
        strip_reserved(Edge::Top, top, r(0, 85, 2560, 1392)),
        "another bar below it"
    );
    assert!(
        !strip_reserved(Edge::Top, top, r(0, 0, 2560, 1392)),
        "the work area starts at the monitor's top"
    );
    let dock = r(0, 1355, 2560, 1440);
    assert!(strip_reserved(Edge::Bottom, dock, r(0, 0, 2560, 1355)));
    assert!(!strip_reserved(Edge::Bottom, dock, r(0, 0, 2560, 1440)));
}

#[test]
fn the_work_area_check_is_armed_once_and_taken_once() {
    let mut check = WorkAreaCheck::new();
    assert_eq!(check.take(), None, "nothing armed, nothing to read");
    let first = r(0, 0, 2560, 28);
    assert!(
        check.arm(Edge::Top, first),
        "the first direct SETPOS starts the timer"
    );
    assert!(
        !check.arm(Edge::Bottom, r(0, 1355, 2560, 1440)),
        "a later SETPOS does not arm it again"
    );
    assert_eq!(
        check.take(),
        Some((Edge::Top, first)),
        "the timer reads the first strip"
    );
    assert_eq!(check.take(), None, "the check runs once");
    assert!(
        !check.arm(Edge::Top, first),
        "and is never armed again after it ran"
    );
}

#[test]
fn s1b_rects_at_100_percent_with_the_taskbar_visible() {
    // QUERYPOS answers (0,0,2560,1392) for the monitor rectangle (the 48 px taskbar is cut off the bottom).
    let q = r(0, 0, 2560, 1392);
    assert_eq!(cut(Edge::Top, q, 37), r(0, 0, 2560, 37));
    assert_eq!(cut(Edge::Bottom, q, 85), r(0, 1307, 2560, 1392));
}

#[test]
fn the_guard_hides_the_taskbar_so_the_dock_strip_starts_at_the_monitor_edge() {
    let q = r(0, 0, 2560, 1440);
    assert_eq!(cut(Edge::Bottom, q, 85), r(0, 1355, 2560, 1440));
}

#[test]
fn the_secondary_monitor_keeps_its_negative_x() {
    let q = r(-2560, 0, 0, 1392);
    assert_eq!(cut(Edge::Top, q, 37), r(-2560, 0, 0, 37));
    assert_eq!(cut(Edge::Bottom, q, 85), r(-2560, 1307, 0, 1392));
}

#[test]
fn a_thickness_larger_than_the_answer_is_clamped() {
    assert_eq!(cut(Edge::Top, r(0, 0, 100, 20), 50), r(0, 0, 100, 20));
    assert_eq!(cut(Edge::Bottom, r(0, 0, 100, 20), -5), r(0, 20, 100, 20));
}

#[test]
fn setpos_only_when_the_strip_changed() {
    let s = r(0, 1307, 2560, 1392);
    assert!(needs_setpos(None, s));
    assert!(!needs_setpos(Some(s), s));
    assert!(needs_setpos(Some(s), r(0, 1308, 2560, 1392)));
}

#[test]
fn a_setpos_that_did_not_reach_explorer_is_not_committed_and_is_sent_again() {
    let s = r(0, 0, 2560, 37);
    // Delivered: explorer answers TRUE.
    assert_eq!(committed_after(None, s, 1), Some(s));
    // Not delivered (0): still nothing committed, so the next layout needs SETPOS again.
    let after = committed_after(None, s, 0);
    assert_eq!(after, None);
    assert!(needs_setpos(after, s));
    // A failed move keeps the older strip (which is what explorer holds), and the new one is still due.
    let old = r(0, 0, 2560, 30);
    let kept = committed_after(Some(old), s, 0);
    assert_eq!(kept, Some(old));
    assert!(needs_setpos(kept, s));
}

#[test]
fn moving_the_dock_to_another_monitor_changes_the_strip_and_only_the_strip() {
    // The dock moves from DISPLAY1 (0..2560) to DISPLAY2 (-2560..0): same registration, new QUERYPOS rect.
    let on_1 = cut(Edge::Bottom, r(0, 0, 2560, 1392), 85);
    let on_2 = cut(Edge::Bottom, r(-2560, 0, 0, 1392), 85);
    assert!(needs_setpos(Some(on_1), on_2));
    assert_eq!((on_2.top, on_2.bottom), (on_1.top, on_1.bottom));
    // A top bar next to it is untouched: its strip does not depend on the bottom edge.
    assert_eq!(
        cut(Edge::Top, r(0, 0, 2560, 1392), 37),
        cut(Edge::Top, r(0, 0, 2560, 1440), 37)
    );
}
