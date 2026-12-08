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

#[test]
fn one_entry_per_power_with_unique_keys() {
    let e = entries();
    assert_eq!(e.len(), 7);
    for (i, a) in e.iter().enumerate() {
        assert_eq!(a.kind, Kind::Action);
        assert!(a.key.starts_with("act:"));
        assert!(a.admin_path.is_none());
        assert!(!a.keywords.is_empty());
        assert_eq!(a.folded, fold(&a.name));
        assert!(
            e.iter().skip(i + 1).all(|b| b.key != a.key),
            "duplicate key {}",
            a.key
        );
    }
}

#[test]
fn power_of_round_trips_every_entry() {
    let found: Vec<Power> = entries().iter().filter_map(|e| power_of(&e.key)).collect();
    assert_eq!(found, ALL.to_vec());
    assert_eq!(power_of("app:x"), None);
    assert_eq!(power_of("act:nope"), None);
}

#[test]
fn armed_texts() {
    assert_eq!(
        armed_text(Power::ShutDown),
        "Press Enter again to shut down"
    );
    assert_eq!(
        armed_text(Power::UpdateShutDown),
        "Press Enter again to update and shut down"
    );
    assert_eq!(
        armed_text(Power::UpdateRestart),
        "Press Enter again to update and restart"
    );
    assert_eq!(armed_text(Power::SignOut), "Press Enter again to sign out");
    assert_eq!(armed_text(Power::Restart), "Press Enter again to restart");
    for p in ALL {
        assert!(armed_text(p).starts_with("Press Enter again to "));
    }
}

#[test]
fn synonyms_are_the_spec_ones() {
    let e = entries();
    let has = |key: &str, word: &str| {
        e.iter()
            .find(|a| a.key == key)
            .unwrap()
            .keywords
            .iter()
            .any(|k| k.text == word)
    };
    assert!(has("act:restart", "reboot"));
    assert!(has("act:shutdown", "power off"));
    assert!(has("act:signout", "log off"));
    assert!(has("act:update-restart", "install updates"));
    assert!(has("act:update-restart", "update and reboot"));
    assert!(has("act:update-shutdown", "update"));
}

#[test]
fn only_the_update_powers_are_update_actions() {
    let updates: Vec<Power> = ALL.into_iter().filter(|p| is_update(*p)).collect();
    assert_eq!(updates, vec![Power::UpdateRestart, Power::UpdateShutDown]);
}
