use super::*;

fn w(hwnd: isize, minimized: bool) -> AppWindow {
    AppWindow { hwnd, minimized }
}

#[test]
fn not_running_launches_once() {
    assert_eq!(click_action(&[], false, false), ClickAction::Launch);
    assert_eq!(click_action(&[], false, true), ClickAction::Ignore);
    // A stale foreground flag changes nothing without windows.
    assert_eq!(click_action(&[], true, false), ClickAction::Launch);
}

#[test]
fn a_background_app_comes_forward_on_its_most_recent_window() {
    assert_eq!(
        click_action(&[w(5, false), w(6, false)], false, false),
        ClickAction::Activate {
            hwnd: 5,
            restore: false
        }
    );
}

#[test]
fn a_minimised_most_recent_window_is_restored() {
    assert_eq!(
        click_action(&[w(5, true), w(6, false)], false, false),
        ClickAction::Activate {
            hwnd: 5,
            restore: true
        }
    );
}

#[test]
fn the_foreground_app_minimises_all_its_open_windows() {
    assert_eq!(
        click_action(&[w(5, false)], true, false),
        ClickAction::MinimizeAll(vec![5])
    );
    assert_eq!(
        click_action(&[w(5, false), w(6, true), w(7, false)], true, false),
        ClickAction::MinimizeAll(vec![5, 7])
    );
}

#[test]
fn a_foreground_app_with_everything_minimised_is_restored_instead() {
    assert_eq!(
        click_action(&[w(5, true), w(6, true)], true, false),
        ClickAction::Activate {
            hwnd: 5,
            restore: true
        }
    );
}

#[test]
fn starting_does_not_block_activating_an_existing_window() {
    assert_eq!(
        click_action(&[w(5, false)], false, true),
        ClickAction::Activate {
            hwnd: 5,
            restore: false
        }
    );
}

#[test]
fn a_minimised_window_is_restored_then_raised() {
    assert_eq!(
        raise_plan(true, false, true, false),
        Some(RaisePlan {
            restore: true,
            attach: true
        })
    );
    // Never in front while minimised, but a stale foreground answer still restores.
    assert_eq!(
        raise_plan(true, true, true, false),
        Some(RaisePlan {
            restore: true,
            attach: true
        })
    );
}

#[test]
fn a_background_window_is_raised_without_a_restore() {
    assert_eq!(
        raise_plan(false, false, true, false),
        Some(RaisePlan {
            restore: false,
            attach: true
        })
    );
}

#[test]
fn a_window_that_is_in_front_already_is_left_alone() {
    assert_eq!(raise_plan(false, true, true, false), None);
}

#[test]
fn no_attachment_after_other_input_or_to_a_hung_window() {
    assert_eq!(
        raise_plan(false, false, false, false),
        Some(RaisePlan {
            restore: false,
            attach: false
        })
    );
    assert_eq!(
        raise_plan(true, false, true, true),
        Some(RaisePlan {
            restore: true,
            attach: false
        })
    );
}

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
