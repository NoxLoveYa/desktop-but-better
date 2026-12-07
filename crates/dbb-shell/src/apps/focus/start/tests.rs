use super::*;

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
    assert!(granted.plain);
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
