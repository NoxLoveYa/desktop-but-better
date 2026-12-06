use super::explorer_cache::IdCache;
use super::explorer_call::{rc_from_words, route, Route};
use super::notice::{is_registered, pos_notice, set_registered, PosNotice};
use super::relayout::RELAYOUT_STEPS_MS;
use super::work_area::WorkAreaCheck;
use super::*;

mod id_cache;
mod ladder;
mod strip;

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
