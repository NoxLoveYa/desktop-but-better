use dbb_win::session::PowerAction;

use super::*;
use crate::launcher::power::RefusalKind;

const OTHERS: &str = "Someone else is still signed in to this PC.";

fn refusal(action: Power, kind: RefusalKind, text: &str) -> Refusal {
    Refusal {
        action,
        kind,
        text: text.into(),
    }
}

/// A launcher whose power calls answer `answer`.
fn answering(answer: Result<(), PowerError>) -> Harness {
    let h = running();
    *h.runner.power_answer.borrow_mut() = answer;
    h
}

/// Runs a plain power intent with the panel closed and takes what the app is asked to do.
fn power_and_requests(h: &mut Harness, power: Power) -> Vec<AppRequest> {
    assert_eq!(h.launcher.execute(Intent::Power(power)), None);
    h.launcher.on_data();
    h.launcher.take_requests()
}

#[test]
fn a_refused_restart_is_handed_back_as_a_request_with_the_others_text() {
    let mut h = answering(Err(PowerError::OthersSignedIn));
    let requests = power_and_requests(&mut h, Power::Restart);
    assert_eq!(h.runner.calls(), [Call::Power(PowerAction::Restart)]);
    assert_eq!(
        requests,
        vec![AppRequest::PowerRefused(refusal(
            Power::Restart,
            RefusalKind::OthersSignedIn,
            OTHERS
        ))]
    );
    assert!(h.launcher.take_requests().is_empty(), "handed over once");
    assert_eq!(h.launcher.refusal().map(|r| r.action), Some(Power::Restart));
}

#[test]
fn the_reopened_panel_arms_the_anyway_row_and_the_second_enter_forces_once() {
    let mut h = answering(Err(PowerError::OthersSignedIn));
    power_and_requests(&mut h, Power::Restart);
    // The app opens the launcher; the panel reads the refusal and shows it with the armed row.
    *h.runner.power_answer.borrow_mut() = Ok(());
    h.launcher.panel_opened();
    let shown = h.launcher.refusal().expect("shown at this open");
    assert!(shown.offers_anyway());
    assert_eq!(shown.text, OTHERS);
    assert!(h.launcher.execute_anyway(Power::Restart));
    // The panel is still open: the call starts when it has closed.
    assert_eq!(h.runner.calls(), [Call::Power(PowerAction::Restart)]);
    h.launcher.panel_closed();
    assert_eq!(
        h.runner.calls(),
        [
            Call::Power(PowerAction::Restart),
            Call::Power(PowerAction::RestartAnyway)
        ]
    );
    assert!(!h.launcher.execute_anyway(Power::Restart), "used up");
    assert_eq!(h.launcher.refusal(), None);
}

#[test]
fn each_refused_action_has_its_own_forced_twin() {
    let pairs = [
        (Power::Restart, PowerAction::RestartAnyway),
        (Power::ShutDown, PowerAction::ShutDownAnyway),
        (Power::UpdateRestart, PowerAction::UpdateRestartAnyway),
        (Power::UpdateShutDown, PowerAction::UpdateShutDownAnyway),
    ];
    for (power, twin) in pairs {
        let mut h = answering(Err(PowerError::OthersSignedIn));
        power_and_requests(&mut h, power);
        assert!(h.launcher.execute_anyway(power));
        let calls = h.runner.calls();
        assert_eq!(calls.last(), Some(&Call::Power(twin)));
    }
}

#[test]
fn a_plain_action_never_forces_whatever_was_refused_before() {
    let mut h = answering(Err(PowerError::OthersSignedIn));
    power_and_requests(&mut h, Power::Restart);
    // Picked again as a plain row: a plain attempt, and the old refusal is gone.
    h.launcher.execute(Intent::Power(Power::Restart));
    let calls = h.runner.calls();
    assert_eq!(calls.last(), Some(&Call::Power(PowerAction::Restart)));
    assert!(calls
        .iter()
        .all(|c| !matches!(c, Call::Power(a) if a.forces_others())));
    assert_eq!(h.launcher.refusal(), None);
    assert!(!h.launcher.execute_anyway(Power::Restart));
}

#[test]
fn no_forced_action_exists_before_the_plain_one_was_refused() {
    let mut h = running();
    for power in [
        Power::Restart,
        Power::ShutDown,
        Power::UpdateRestart,
        Power::UpdateShutDown,
        Power::Lock,
    ] {
        assert!(!h.launcher.execute_anyway(power));
    }
    assert!(h.runner.calls().is_empty());
}

#[test]
fn the_anyway_row_is_for_the_refused_action_only() {
    let mut h = answering(Err(PowerError::OthersSignedIn));
    power_and_requests(&mut h, Power::Restart);
    let before = h.runner.calls().len();
    assert!(!h.launcher.execute_anyway(Power::ShutDown));
    assert_eq!(h.runner.calls().len(), before);
    assert!(
        h.launcher.execute_anyway(Power::Restart),
        "the refusal is still there"
    );
}

#[test]
fn the_refusal_is_shown_at_one_open_only() {
    let mut h = answering(Err(PowerError::OthersSignedIn));
    power_and_requests(&mut h, Power::ShutDown);
    h.launcher.panel_opened();
    assert!(h.launcher.refusal().is_some());
    h.launcher.panel_closed();
    h.launcher.panel_opened();
    assert_eq!(h.launcher.refusal(), None);
    assert!(!h.launcher.execute_anyway(Power::ShutDown));
}

#[test]
fn a_scheduled_shutdown_is_reported_with_its_own_text_and_offers_no_anyway() {
    let mut h = answering(Err(PowerError::Scheduled));
    let requests = power_and_requests(&mut h, Power::ShutDown);
    assert_eq!(
        requests,
        vec![AppRequest::PowerRefused(refusal(
            Power::ShutDown,
            RefusalKind::Scheduled,
            "A shutdown is already scheduled."
        ))]
    );
    assert!(!h.launcher.refusal().unwrap().offers_anyway());
    assert!(!h.launcher.execute_anyway(Power::ShutDown));
}

#[test]
fn other_failures_are_logged_and_not_handed_back() {
    let mut h = answering(Err(PowerError::Other("LockWorkStation failed".into())));
    assert!(power_and_requests(&mut h, Power::Lock).is_empty());
    assert_eq!(h.launcher.refusal(), None);
}

#[test]
fn a_successful_call_hands_nothing_back() {
    let mut h = answering(Ok(()));
    assert!(power_and_requests(&mut h, Power::Restart).is_empty());
    assert_eq!(h.launcher.refusal(), None);
}

#[test]
fn a_power_intent_given_while_the_panel_is_open_starts_after_the_close() {
    let mut h = running();
    h.launcher.panel_opened();
    h.launcher.execute(Intent::Power(Power::Sleep));
    assert!(h.runner.calls().is_empty());
    h.launcher.panel_closed();
    assert_eq!(h.runner.calls(), [Call::Power(PowerAction::Sleep)]);
    h.launcher.panel_opened();
    h.launcher.panel_closed();
    assert_eq!(h.runner.calls().len(), 1, "started once");
}

#[test]
fn windows_start_comes_back_as_a_request_from_execute() {
    let mut h = running();
    assert_eq!(
        h.launcher.execute(Intent::WindowsStart),
        Some(AppRequest::WindowsStart)
    );
    assert!(h.runner.calls().is_empty());
}
