use super::*;

const ALL: [Power; 7] = [
    Power::Lock,
    Power::Sleep,
    Power::SignOut,
    Power::Restart,
    Power::ShutDown,
    Power::UpdateRestart,
    Power::UpdateShutDown,
];

fn refusal(action: Power, kind: RefusalKind) -> Refusal {
    Refusal {
        action,
        kind,
        text: "text".into(),
    }
}

fn at(base: Instant, secs: u64) -> Instant {
    base + Duration::from_secs(secs)
}

#[test]
fn every_panel_power_maps_to_the_plain_action_and_never_to_a_forced_one() {
    let expected = [
        PowerAction::Lock,
        PowerAction::Sleep,
        PowerAction::SignOut,
        PowerAction::Restart,
        PowerAction::ShutDown,
        PowerAction::UpdateRestart,
        PowerAction::UpdateShutDown,
    ];
    for (power, action) in ALL.into_iter().zip(expected) {
        assert_eq!(action_of(power), action);
        assert!(!action_of(power).forces_others());
    }
}

#[test]
fn the_two_refusals_have_their_own_text_and_other_failures_are_not_handed_back() {
    let others = refusal_of(Power::Restart, &PowerError::OthersSignedIn).unwrap();
    assert_eq!(others.kind, RefusalKind::OthersSignedIn);
    assert_eq!(others.action, Power::Restart);
    assert_eq!(others.text, "Someone else is still signed in to this PC.");
    assert!(others.offers_anyway());
    let scheduled = refusal_of(Power::ShutDown, &PowerError::Scheduled).unwrap();
    assert_eq!(scheduled.kind, RefusalKind::Scheduled);
    assert_eq!(scheduled.text, "A shutdown is already scheduled.");
    assert!(!scheduled.offers_anyway());
    assert_eq!(
        refusal_of(Power::Lock, &PowerError::Other("x".into())),
        None
    );
}

#[test]
fn an_action_waits_while_the_panel_is_open_and_starts_when_it_closes() {
    let mut state = PowerState::default();
    assert!(
        state.may_start(Power::Lock, PowerAction::Lock),
        "closed: at once"
    );
    state.opened(Instant::now());
    assert!(!state.may_start(Power::Sleep, PowerAction::Sleep));
    assert!(
        !state.may_start(Power::Restart, PowerAction::Restart),
        "the last pick wins"
    );
    assert_eq!(state.closed(), Some((Power::Restart, PowerAction::Restart)));
    assert_eq!(state.closed(), None);
    assert!(state.may_start(Power::Lock, PowerAction::Lock));
}

#[test]
fn a_refusal_is_shown_at_the_next_open_and_is_gone_at_the_one_after() {
    let t0 = Instant::now();
    let mut state = PowerState::default();
    state.refused(refusal(Power::Restart, RefusalKind::OthersSignedIn), t0);
    assert!(state.refusal(t0).is_some());
    state.opened(at(t0, 1));
    assert_eq!(
        state.refusal(at(t0, 1)).map(|r| r.action),
        Some(Power::Restart)
    );
    state.closed();
    state.opened(at(t0, 30));
    assert_eq!(state.refusal(at(t0, 30)), None);
}

#[test]
fn a_refusal_nobody_showed_expires() {
    let t0 = Instant::now();
    let mut state = PowerState::default();
    state.refused(refusal(Power::Restart, RefusalKind::OthersSignedIn), t0);
    assert!(state.refusal(at(t0, 299)).is_some());
    assert_eq!(state.refusal(at(t0, 300)), None);
    state.opened(at(t0, 301));
    assert_eq!(state.refusal(at(t0, 301)), None);
    assert_eq!(state.take_anyway(Power::Restart, at(t0, 301)), None);
}

#[test]
fn the_anyway_twin_is_only_for_the_refused_action_and_only_once() {
    let t0 = Instant::now();
    let pairs = [
        (Power::Restart, PowerAction::RestartAnyway),
        (Power::ShutDown, PowerAction::ShutDownAnyway),
        (Power::UpdateRestart, PowerAction::UpdateRestartAnyway),
        (Power::UpdateShutDown, PowerAction::UpdateShutDownAnyway),
    ];
    for (power, twin) in pairs {
        let mut state = PowerState::default();
        assert_eq!(
            state.take_anyway(power, t0),
            None,
            "nothing was refused yet"
        );
        state.refused(refusal(power, RefusalKind::OthersSignedIn), t0);
        for other in ALL.into_iter().filter(|o| *o != power) {
            assert_eq!(state.take_anyway(other, t0), None, "{other:?}");
        }
        assert_eq!(state.take_anyway(power, t0), Some(twin));
        assert!(twin.forces_others());
        assert_eq!(state.take_anyway(power, t0), None, "once");
        assert_eq!(state.refusal(t0), None);
    }
}

#[test]
fn a_scheduled_shutdown_offers_no_anyway() {
    let t0 = Instant::now();
    let mut state = PowerState::default();
    state.refused(refusal(Power::Restart, RefusalKind::Scheduled), t0);
    assert_eq!(state.take_anyway(Power::Restart, t0), None);
}

#[test]
fn starting_a_plain_action_drops_the_refusal() {
    let t0 = Instant::now();
    let mut state = PowerState::default();
    state.refused(refusal(Power::Restart, RefusalKind::OthersSignedIn), t0);
    state.forget_refusal();
    assert_eq!(state.take_anyway(Power::Restart, t0), None);
}

#[test]
fn a_newer_refusal_replaces_the_older_one() {
    let t0 = Instant::now();
    let mut state = PowerState::default();
    state.refused(refusal(Power::Restart, RefusalKind::OthersSignedIn), t0);
    state.refused(refusal(Power::ShutDown, RefusalKind::OthersSignedIn), t0);
    assert_eq!(state.take_anyway(Power::Restart, t0), None);
    assert_eq!(
        state.take_anyway(Power::ShutDown, t0),
        Some(PowerAction::ShutDownAnyway)
    );
}
