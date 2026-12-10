use super::*;

#[test]
fn console_and_multimedia_always_move() {
    for (console, comms) in [
        (Some("A"), Some("A")),
        (Some("A"), Some("B")),
        (None, None),
        (None, Some("B")),
    ] {
        let roles = roles_to_set(console, comms).list();
        assert_eq!(
            &roles[..2],
            &[eConsole, eMultimedia],
            "{console:?} {comms:?}"
        );
    }
}

#[test]
fn communications_follows_when_it_was_not_split() {
    let roles = roles_to_set(Some("headset"), Some("headset"));
    assert!(roles.communications);
    assert_eq!(roles.list(), [eConsole, eMultimedia, eCommunications]);
}

#[test]
fn communications_stays_when_the_user_split_it() {
    let roles = roles_to_set(Some("speakers"), Some("headset"));
    assert!(!roles.communications);
    assert_eq!(roles.list(), [eConsole, eMultimedia]);
    // Also when there is no console default but a communications one.
    assert!(!roles_to_set(None, Some("headset")).communications);
}

/// The calls `apply` made, and the roles that fail.
struct Fake {
    calls: Vec<(String, ERole)>,
    fail_on: Vec<(String, ERole)>,
}

impl Fake {
    fn set(&mut self, id: &str, role: ERole) -> Result<(), i32> {
        self.calls.push((id.to_string(), role));
        if self.fail_on.contains(&(id.to_string(), role)) {
            Err(7)
        } else {
            Ok(())
        }
    }
}

fn steps_before(old: [Option<&str>; 3]) -> Vec<Step> {
    [eConsole, eMultimedia, eCommunications]
        .into_iter()
        .zip(old)
        .map(|(r, d)| (r, d.map(str::to_string)))
        .collect()
}

#[test]
fn the_steps_carry_the_previous_default_of_each_role() {
    let roles = roles_to_set(Some("A"), Some("A"));
    let steps = roles.steps(|r| (r != eMultimedia).then(|| "A".to_string()));
    assert_eq!(steps, steps_before([Some("A"), None, Some("A")]));
    let split = roles_to_set(Some("A"), Some("B")).steps(|_| Some("A".into()));
    assert_eq!(split, steps_before([Some("A"), Some("A"), None])[..2]);
}

#[test]
fn a_switch_sets_every_role_in_order() {
    let mut fake = Fake {
        calls: Vec::new(),
        fail_on: Vec::new(),
    };
    let steps = steps_before([Some("A"), Some("A"), Some("A")]);
    assert_eq!(apply("B", &steps, |i, r| fake.set(i, r)), Ok(()));
    let want: Vec<_> = [eConsole, eMultimedia, eCommunications]
        .into_iter()
        .map(|r| ("B".to_string(), r))
        .collect();
    assert_eq!(fake.calls, want);
}

#[test]
fn a_later_failure_puts_the_earlier_roles_back() {
    let mut fake = Fake {
        calls: Vec::new(),
        fail_on: vec![("B".into(), eCommunications)],
    };
    let steps = steps_before([Some("A"), Some("C"), Some("A")]);
    assert_eq!(apply("B", &steps, |i, r| fake.set(i, r)), Err(7));
    assert_eq!(
        fake.calls,
        [
            ("B".to_string(), eConsole),
            ("B".to_string(), eMultimedia),
            ("B".to_string(), eCommunications),
            ("A".to_string(), eConsole),
            ("C".to_string(), eMultimedia),
        ]
    );
}

#[test]
fn a_first_failure_has_nothing_to_undo() {
    let mut fake = Fake {
        calls: Vec::new(),
        fail_on: vec![("B".into(), eConsole)],
    };
    let steps = steps_before([Some("A"), Some("A"), Some("A")]);
    assert_eq!(apply("B", &steps, |i, r| fake.set(i, r)), Err(7));
    assert_eq!(fake.calls, [("B".to_string(), eConsole)]);
}

#[test]
fn the_undo_skips_a_role_that_had_no_device_and_ignores_its_own_errors() {
    let mut fake = Fake {
        calls: Vec::new(),
        fail_on: vec![("B".into(), eCommunications), ("A".into(), eConsole)],
    };
    let steps = steps_before([Some("A"), None, Some("A")]);
    assert_eq!(apply("B", &steps, |i, r| fake.set(i, r)), Err(7));
    assert_eq!(
        fake.calls.last(),
        Some(&("A".to_string(), eConsole)),
        "the console undo was tried; the role without a device was not"
    );
    assert_eq!(fake.calls.len(), 4);
}

#[test]
fn a_role_that_already_had_the_device_is_not_set_back() {
    let mut fake = Fake {
        calls: Vec::new(),
        fail_on: vec![("B".into(), eMultimedia)],
    };
    let steps = steps_before([Some("B"), Some("A"), None]);
    assert_eq!(apply("B", &steps, |i, r| fake.set(i, r)), Err(7));
    assert_eq!(fake.calls.len(), 2, "only the two sets");
}

#[test]
fn a_missing_communications_default_is_filled() {
    assert!(roles_to_set(Some("speakers"), None).communications);
    assert!(roles_to_set(None, None).communications);
}
