use super::*;
use crate::apps::focus::Live;

const W: Hwnd = 100;
const DIALOG: Hwnd = 101;

fn plan_of(grant: bool) -> Plan {
    Plan {
        foreground_to: DIALOG,
        grant,
    }
}

#[test]
fn the_rest_of_the_ladder_goes_to_a_thread_only_when_the_first_half_was_refused_and_we_are_entitled(
) {
    // Took the foreground: done here, whatever the entitlement.
    assert_eq!(next_half(true, true), Next::Here);
    assert_eq!(next_half(true, false), Next::Here);
    // Refused, and other input since the click: nothing beyond the plain call, so no thread either.
    assert_eq!(next_half(false, false), Next::Here);
    // Refused, entitled: the attach, the keys and their waits run on the activation's own thread.
    assert_eq!(next_half(false, true), Next::Thread);
}

#[test]
fn the_ui_thread_never_waits_and_the_activation_thread_does() {
    let ui = ui_req(W, &plan_of(true));
    assert_eq!(ui.waits, 0, "the UI thread's first half pauses for nothing");
    let thread = thread_req(ui);
    assert_eq!(thread.waits, ladder::WAIT_TICKS);
    assert_eq!(Req { waits: 0, ..thread }, ui, "nothing else changes");
}

#[test]
fn the_ui_request_makes_the_plain_call_and_follows_the_plans_entitlement() {
    let granted = ui_req(W, &plan_of(true));
    assert_eq!((granted.hwnd, granted.foreground_to), (W, DIALOG));
    assert!(
        granted.plain && granted.restore,
        "the shell restores itself"
    );
    assert!(granted.entitled && granted.z_order);
    let other_input = ui_req(W, &plan_of(false));
    assert!(other_input.plain, "Windows decides whether to flash");
    assert!(!other_input.entitled && !other_input.z_order);
}

#[test]
fn the_switchers_other_input_is_measured_from_alts_release() {
    let grace = crate::apps::pending::INPUT_GRACE_MS;
    let commit = 7_000;
    let anchor = Entitlement::Switch {
        commit: Some(commit),
    }
    .anchor(9_999);
    assert_eq!(anchor, commit);
    // The release itself and the keys settling around it are the same gesture.
    assert!(entitled_since(anchor, Some(commit)));
    assert!(entitled_since(anchor, Some(commit + grace)));
    // A key or a click after that is other input.
    assert!(!entitled_since(anchor, Some(commit + grace + 1)));
    assert!(!entitled_since(anchor, None));
}

#[test]
fn a_thread_of_an_older_activation_is_stale() {
    assert!(is_current(4, 4));
    assert!(!is_current(3, 4));
    // The real counter: the older activation's check fails as soon as a newer one starts, whatever the input is.
    let older = activation_guard(tick_now());
    let _newer = activation_guard(tick_now());
    assert!(!older(), "a newer activation has taken over");
}

fn facts(front_is_target: bool, click_is_last_input: bool) -> Facts {
    Facts {
        hwnd: W,
        live: Live {
            alive: true,
            visible: true,
            cloaked: false,
            minimized: false,
        },
        front_is_target,
        popup: None,
        click_is_last_input,
    }
}

#[test]
fn an_activation_that_is_not_entitled_takes_no_number_and_cancels_nothing() {
    let counter = AtomicU64::new(0);
    let entitled = claim(&counter, true).expect("a number");
    // Other input since the click: the plain call only, and the thread of the entitled activation runs on.
    assert_eq!(claim(&counter, false), None);
    assert!(is_current(entitled, counter.load(Ordering::SeqCst)));
    // A newer entitled activation does cancel it.
    let newer = claim(&counter, true).expect("a number");
    assert!(newer > entitled);
    assert!(!is_current(entitled, counter.load(Ordering::SeqCst)));
}

#[test]
fn an_activation_with_nothing_to_do_is_still_counted_when_entitled() {
    // The window is already in front: no plan, but the click still supersedes an older activation's thread.
    let counter = AtomicU64::new(0);
    let older = claim(&counter, true).expect("a number");
    let (number, plan) = open(&counter, &facts(true, true));
    assert_eq!(plan, None);
    assert!(number.is_some_and(|n| n > older));
    assert!(!is_current(older, counter.load(Ordering::SeqCst)));
    // Not entitled and nothing to do: not counted.
    let before = counter.load(Ordering::SeqCst);
    assert_eq!(open(&counter, &facts(true, false)), (None, None));
    assert_eq!(counter.load(Ordering::SeqCst), before);
}

#[test]
fn a_hand_over_to_the_helper_is_counted_and_carries_the_number() {
    // The number is taken with the plan, before the elevated party is looked at: the hand-over of an elevated target (no
    // first half) is counted like any other, and the activation it makes carries it.
    let counter = AtomicU64::new(0);
    let (number, plan) = open(&counter, &facts(false, true));
    let plan = plan.expect("a plan");
    assert_eq!(number, Some(1));
    let turn = Turn { anchor: 50, number };
    let a = admin_activation(W, &plan, turn, false);
    assert_eq!((a.anchor, a.number), (50, Some(1)));
    assert!(a.grant && a.escalate && !a.restored);
    // Not entitled: no number, nothing to escalate.
    let (number, plan) = open(&counter, &facts(false, false));
    let a = admin_activation(
        W,
        &plan.expect("a plan"),
        Turn { anchor: 51, number },
        false,
    );
    assert_eq!((a.number, a.grant, a.escalate), (None, false, false));
}

#[test]
fn only_an_entitled_activation_has_a_guard_that_can_say_yes() {
    use dbb_activate::Os;
    let mut none = os_of(Turn {
        anchor: tick_now(),
        number: None,
    });
    assert!(!none.entitled(), "nothing beyond the plain call");
    let mine = LATEST.fetch_add(1, Ordering::SeqCst) + 1;
    let mut older = os_of(Turn {
        anchor: tick_now(),
        number: Some(mine),
    });
    let _newer = LATEST.fetch_add(1, Ordering::SeqCst);
    assert!(!older.entitled(), "a newer activation has taken over");
}

#[test]
fn the_helper_is_told_about_a_restore_the_shell_queued() {
    let restore = |queued| Step::Restore {
        queued,
        activate: true,
    };
    let report = |steps: Vec<Step>| Report {
        way: dbb_activate::Way::Failed,
        before: String::new(),
        after: String::new(),
        steps,
    };
    assert!(restore_queued(&report(vec![
        restore(true),
        Step::Plain { error: Some(5) }
    ])));
    assert!(!restore_queued(&report(vec![restore(false)])));
    assert!(!restore_queued(&report(vec![Step::Plain {
        error: Some(5)
    }])));
}
