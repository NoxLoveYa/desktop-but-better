use super::*;

#[test]
fn a_launch_never_runs_on_the_calling_thread() {
    let (tx, rx) = std::sync::mpsc::channel();
    // No AUMID and no path: the worker answers with an error without starting anything.
    launch(Target::default(), move |result| {
        tx.send((std::thread::current().id(), result)).unwrap()
    });
    let (worker, result) = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the worker answered");
    assert_ne!(worker, std::thread::current().id());
    assert!(result.is_err());
}

#[test]
fn attempts_prefer_the_aumid_then_the_path() {
    let t = Target {
        aumid: Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into()),
        path: Some(r"C:\Windows\System32\calc.exe".into()),
        args: Some("/x".into()),
    };
    assert_eq!(
        t.attempts(),
        vec![
            Attempt {
                file: r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into(),
                args: None
            },
            Attempt {
                file: r"C:\Windows\System32\calc.exe".into(),
                args: Some("/x".into())
            },
        ]
    );
}

#[test]
fn empty_and_blank_fields_are_ignored() {
    let t = Target {
        aumid: Some("  ".into()),
        path: Some("a.exe".into()),
        args: Some("".into()),
    };
    assert_eq!(
        t.attempts(),
        vec![Attempt {
            file: "a.exe".into(),
            args: None
        }]
    );
    assert!(Target::default().attempts().is_empty());
    assert!(Target::from_pin(&dbb_config::Pin::default()).is_none());
}

#[test]
fn the_app_id_follows_the_aumid_then_the_path() {
    use super::super::AppId;
    let both = Target {
        aumid: Some("A!B".into()),
        path: Some("C:/X.exe".into()),
        args: None,
    };
    assert_eq!(both.app_id(), Some(AppId::Aumid("a!b".into())));
    assert_eq!(
        Target::from_path("C:/X.exe").app_id(),
        Some(AppId::Path("c:\\x.exe".into()))
    );
    assert_eq!(Target::default().app_id(), None);
}

#[test]
fn every_identity_of_a_target_is_listed_aumid_first() {
    use super::super::AppId;
    let both = Target {
        aumid: Some("A!B".into()),
        path: Some("C:/X.exe".into()),
        args: None,
    };
    assert_eq!(
        both.app_ids(),
        vec![AppId::Aumid("a!b".into()), AppId::Path("c:\\x.exe".into())]
    );
    assert_eq!(
        Target::from_path(r"C:\Windows\explorer.exe").app_ids(),
        vec![AppId::explorer()]
    );
    assert!(Target::default().app_ids().is_empty());
}

#[test]
fn a_pin_maps_to_a_target() {
    let pin = dbb_config::Pin {
        aumid: Some("A!B".into()),
        path: None,
        args: None,
        name: Some("x".into()),
    };
    assert_eq!(Target::from_pin(&pin), Some(Target::from_aumid("A!B")));
}

#[test]
fn an_elevated_start_goes_through_the_path_only() {
    let both = Target {
        aumid: Some("A!B".into()),
        path: Some(r"C:\x\a.exe".into()),
        args: Some("/y".into()),
    };
    assert_eq!(
        attempts_for(&both, true),
        vec![Attempt {
            file: r"C:\x\a.exe".into(),
            args: Some("/y".into())
        }]
    );
    assert_eq!(attempts_for(&both, false).len(), 2);
    assert!(attempts_for(&Target::from_aumid("A!B"), true).is_empty());
}

#[test]
fn an_elevated_start_without_a_path_fails_without_starting_anything() {
    let (tx, rx) = std::sync::mpsc::channel();
    launch_elevated(Target::from_aumid("A!B"), move |result| {
        tx.send(result).unwrap()
    });
    let result = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the worker answered");
    assert!(result.is_err());
}

#[test]
fn a_dock_activation_asks_for_the_retry_and_keeps_the_click_as_its_entitlement() {
    use focus::{Activated, Entitlement, Way};
    let click = Entitlement::Click { at: 5_000 };
    let mut seen = None;
    let done = activate_with(Source::DockClick, 7, click, None, |h, e, retry, _| {
        seen = Some((h, e, retry));
        Activated::of(Way::AttachedTarget)
    });
    assert_eq!(seen, Some((7, click, true)));
    assert_eq!(done.way, Way::AttachedTarget);
    // The attach fallback and the grant are allowed while the click is still the last input (the mouse may settle).
    assert!(click.is_last_input(Some(5_000)));
    assert!(click.is_last_input(Some(5_000 + super::super::pending::INPUT_GRACE_MS)));
}

#[test]
fn a_dock_click_with_the_setting_on_offers_one_pair_and_a_menu_row_never_a_key() {
    assert_eq!(key_for(Source::DockClick, true).map(|k| k.left), Some(1));
    assert!(key_for(Source::DockClick, false).is_none(), "setting off");
    assert!(
        key_for(Source::Menu, true).is_none(),
        "menu rows never inject"
    );
    assert!(key_for(Source::Menu, false).is_none());
    assert_eq!(
        key_for(Source::Media, true).map(|k| k.left),
        Some(1),
        "the open row of the media popover is a dock click"
    );
    assert!(key_for(Source::Media, false).is_none());
}

#[test]
fn the_key_reaches_the_first_raise_of_the_dock_click() {
    use focus::{Activated, Entitlement, Way};
    let click = Entitlement::Click { at: 5_000 };
    let mut seen = None;
    activate_with(
        Source::DockClick,
        7,
        click,
        key_for(Source::DockClick, true),
        |_, _, retry, key| {
            seen = Some((retry, key.map(|k| k.left)));
            Activated::of(Way::Failed)
        },
    );
    assert_eq!(seen, Some((true, Some(1))));
}

#[test]
fn a_minimise_is_one_request_per_window_in_order_with_nothing_in_between() {
    let mut calls = Vec::new();
    let queued = minimize_with(&[3, 1, 2], focus::Entitlement::Click { at: 1 }, |h| {
        calls.push(h);
        h != 1
    });
    assert_eq!(calls, vec![3, 1, 2]);
    assert_eq!(queued, vec![true, false, true]);
}

#[test]
fn the_age_of_the_click_is_read_on_the_wrapping_tick_clock() {
    use focus::Entitlement;
    assert_eq!(Entitlement::Click { at: 100 }.age_ms(107), Some(7));
    assert_eq!(Entitlement::Click { at: u32::MAX - 1 }.age_ms(3), Some(5));
    assert_eq!(Entitlement::Foreground.age_ms(3), None);
}

#[test]
fn only_a_non_blank_path_counts_as_a_path() {
    assert!(Target::from_path("a.exe").has_path());
    assert!(!Target::from_path("  ").has_path());
    assert!(!Target::from_aumid("A!B").has_path());
}
