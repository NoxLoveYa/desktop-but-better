//! Pure tests of the flag and reason choice. Nothing here calls `perform`: it would lock, sleep or shut the PC down.

use windows::Win32::{
    Security::TOKEN_PRIVILEGES,
    System::Shutdown::{
        SHTDN_REASON_FLAG_PLANNED, SHUTDOWN_FORCE_OTHERS, SHUTDOWN_FORCE_SELF,
        SHUTDOWN_GRACE_OVERRIDE, SHUTDOWN_HYBRID, SHUTDOWN_INSTALL_UPDATES, SHUTDOWN_POWEROFF,
        SHUTDOWN_RESTART,
    },
};

use super::{
    name::{display_name_ex, full_name, user_name, wide_to_name},
    privilege::changed,
    *,
};

use PowerAction as A;

const ALL: [PowerAction; 11] = [
    A::Lock,
    A::Sleep,
    A::SignOut,
    A::Restart,
    A::ShutDown,
    A::UpdateRestart,
    A::UpdateShutDown,
    A::RestartAnyway,
    A::ShutDownAnyway,
    A::UpdateRestartAnyway,
    A::UpdateShutDownAnyway,
];

/// The plain shutdown-family actions and their "anyway" twins.
const TWINS: [(PowerAction, PowerAction); 4] = [
    (A::Restart, A::RestartAnyway),
    (A::ShutDown, A::ShutDownAnyway),
    (A::UpdateRestart, A::UpdateRestartAnyway),
    (A::UpdateShutDown, A::UpdateShutDownAnyway),
];

#[test]
fn actions_with_their_own_api_have_no_shutdown_flags() {
    for fast in [false, true] {
        for a in [A::Lock, A::Sleep, A::SignOut] {
            assert_eq!(shutdown_flags(a, fast), None, "{a:?} fast={fast}");
        }
    }
}

#[test]
fn an_anyway_action_is_its_twin_plus_force_others_and_nothing_else() {
    for (plain, anyway) in TWINS {
        assert_eq!(plain.anyway(), Some(anyway));
        assert!(anyway.forces_others() && !plain.forces_others());
        for fast in [false, true] {
            let base = shutdown_flags(plain, fast).unwrap();
            let forced = shutdown_flags(anyway, fast).unwrap();
            assert_eq!(
                forced,
                base | SHUTDOWN_FORCE_OTHERS.0,
                "{anyway:?} fast={fast}"
            );
            assert_eq!(base & SHUTDOWN_FORCE_OTHERS.0, 0, "{plain:?} fast={fast}");
        }
        assert_eq!(reason(anyway), reason(plain));
    }
}

#[test]
fn forced_shut_down_keeps_the_fast_startup_rule_and_forced_update_shut_down_is_never_hybrid() {
    assert_eq!(
        shutdown_flags(A::ShutDownAnyway, true),
        Some(SHUTDOWN_POWEROFF.0 | SHUTDOWN_HYBRID.0 | SHUTDOWN_FORCE_OTHERS.0)
    );
    assert_eq!(
        shutdown_flags(A::ShutDownAnyway, false),
        Some(SHUTDOWN_POWEROFF.0 | SHUTDOWN_FORCE_OTHERS.0)
    );
    assert_eq!(
        shutdown_flags(A::UpdateShutDownAnyway, true),
        Some(SHUTDOWN_POWEROFF.0 | SHUTDOWN_INSTALL_UPDATES.0 | SHUTDOWN_FORCE_OTHERS.0)
    );
    assert_eq!(
        shutdown_flags(A::UpdateRestartAnyway, false),
        Some(SHUTDOWN_RESTART.0 | SHUTDOWN_INSTALL_UPDATES.0 | SHUTDOWN_FORCE_OTHERS.0)
    );
}

#[test]
fn only_the_shutdown_family_has_an_anyway_twin() {
    for a in [A::Lock, A::Sleep, A::SignOut] {
        assert_eq!(a.anyway(), None, "{a:?}");
        assert!(!a.forces_others(), "{a:?}");
    }
    for (_, anyway) in TWINS {
        assert_eq!(anyway.anyway(), None, "{anyway:?}");
    }
}

#[test]
fn restart_ignores_fast_startup() {
    for fast in [false, true] {
        assert_eq!(
            shutdown_flags(PowerAction::Restart, fast),
            Some(SHUTDOWN_RESTART.0)
        );
    }
}

#[test]
fn shut_down_is_hybrid_only_with_fast_startup() {
    assert_eq!(
        shutdown_flags(PowerAction::ShutDown, false),
        Some(SHUTDOWN_POWEROFF.0)
    );
    assert_eq!(
        shutdown_flags(PowerAction::ShutDown, true),
        Some(SHUTDOWN_POWEROFF.0 | SHUTDOWN_HYBRID.0)
    );
}

#[test]
fn update_restart_installs_updates_and_restarts() {
    for fast in [false, true] {
        assert_eq!(
            shutdown_flags(PowerAction::UpdateRestart, fast),
            Some(SHUTDOWN_RESTART.0 | SHUTDOWN_INSTALL_UPDATES.0)
        );
    }
}

#[test]
fn update_shut_down_is_never_hybrid() {
    for fast in [false, true] {
        let flags = shutdown_flags(PowerAction::UpdateShutDown, fast).unwrap();
        assert_eq!(
            flags,
            SHUTDOWN_POWEROFF.0 | SHUTDOWN_INSTALL_UPDATES.0,
            "fast={fast}"
        );
        assert_eq!(flags & SHUTDOWN_HYBRID.0, 0, "fast={fast}");
    }
}

#[test]
fn no_action_forces_itself_or_shortens_the_grace_and_only_anyway_forces_others() {
    let banned = SHUTDOWN_FORCE_SELF.0 | SHUTDOWN_GRACE_OVERRIDE.0;
    for a in ALL {
        for fast in [false, true] {
            if let Some(flags) = shutdown_flags(a, fast) {
                assert_eq!(flags & banned, 0, "{a:?} fast={fast}");
                assert_eq!(
                    flags & SHUTDOWN_FORCE_OTHERS.0 != 0,
                    a.forces_others(),
                    "{a:?} fast={fast}"
                );
            }
        }
    }
}

#[test]
fn every_reason_is_planned_and_nonzero() {
    for a in ALL {
        let r = reason(a);
        assert_ne!(r, 0, "{a:?}");
        assert_eq!(
            r & SHTDN_REASON_FLAG_PLANNED.0,
            SHTDN_REASON_FLAG_PLANNED.0,
            "{a:?}"
        );
    }
}

#[test]
fn update_actions_use_the_hotfix_reason_and_the_others_use_other() {
    let other = 0x8000_0000;
    let hotfix = 0x8000_0000 | 0x0002_0000 | 0x11;
    for a in ALL {
        let expected = match a {
            A::UpdateRestart
            | A::UpdateShutDown
            | A::UpdateRestartAnyway
            | A::UpdateShutDownAnyway => hotfix,
            _ => other,
        };
        assert_eq!(reason(a), expected, "{a:?}");
    }
}

#[test]
fn wide_name_stops_at_the_nul_and_is_trimmed() {
    let buf: Vec<u16> = "  Ada Lovelace \0junk".encode_utf16().collect();
    assert_eq!(wide_to_name(&buf).as_deref(), Some("Ada Lovelace"));
    let no_nul: Vec<u16> = "Ada".encode_utf16().collect();
    assert_eq!(wide_to_name(&no_nul).as_deref(), Some("Ada"));
}

#[test]
fn empty_wide_name_is_none() {
    assert_eq!(wide_to_name(&[]), None);
    assert_eq!(wide_to_name(&[0, 65]), None);
    let blank: Vec<u16> = "   \0".encode_utf16().collect();
    assert_eq!(wide_to_name(&blank), None);
}

#[test]
fn shutdown_result_maps_the_refusals_the_launcher_acts_on() {
    assert_eq!(shutdown_result(ERROR_SUCCESS), Ok(()));
    // Already on its way: done.
    assert_eq!(shutdown_result(ERROR_SHUTDOWN_IN_PROGRESS), Ok(()));
    assert_eq!(
        shutdown_result(ERROR_SHUTDOWN_IS_SCHEDULED),
        Err(PowerError::Scheduled)
    );
    assert_eq!(
        shutdown_result(WIN32_ERROR(1191)),
        Err(PowerError::OthersSignedIn)
    );
    assert_eq!(
        shutdown_result(ERROR_SHUTDOWN_USERS_LOGGED_ON),
        Err(PowerError::OthersSignedIn)
    );
    assert!(matches!(
        shutdown_result(WIN32_ERROR(5)),
        Err(PowerError::Other(text)) if text.starts_with("InitiateShutdownW failed")
    ));
}

#[test]
fn power_errors_read_as_the_text_the_panel_shows() {
    assert_eq!(
        PowerError::OthersSignedIn.to_string(),
        "Someone else is still signed in to this PC."
    );
    assert_eq!(
        PowerError::Scheduled.to_string(),
        "A shutdown is already scheduled."
    );
    assert_eq!(PowerError::Other("boom".into()).to_string(), "boom");
}

#[test]
fn a_privilege_is_put_back_only_when_the_call_changed_it() {
    let mut previous = TOKEN_PRIVILEGES::default();
    assert!(!changed(&previous));
    previous.PrivilegeCount = 1;
    assert!(changed(&previous));
}

/// Read only: prints what this PC reports. Run with `--ignored --nocapture`.
#[test]
#[ignore = "reads system state"]
fn live_system_state() {
    println!("fast_startup = {}", fast_startup());
    println!("modern_standby = {}", modern_standby());
    println!("user_display_name = {:?}", user_display_name());
    println!(
        "display_name_ex = {:?}, full_name = {:?}, user_name = {:?}",
        display_name_ex(),
        full_name(),
        user_name()
    );
    // Enables the shutdown privilege on our own token and puts it back; no shutdown call is made.
    println!(
        "shutdown privilege guard: {:?}",
        privilege::ShutdownPrivilege::enable().map(|_| ())
    );
}
