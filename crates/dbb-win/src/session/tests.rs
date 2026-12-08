//! Pure tests of the flag and reason choice. Nothing here calls `perform`: it would lock, sleep or shut the PC down.

use windows::Win32::System::Shutdown::{
    SHTDN_REASON_FLAG_PLANNED, SHUTDOWN_FORCE_OTHERS, SHUTDOWN_FORCE_SELF, SHUTDOWN_GRACE_OVERRIDE,
    SHUTDOWN_HYBRID, SHUTDOWN_INSTALL_UPDATES, SHUTDOWN_POWEROFF, SHUTDOWN_RESTART,
};

use super::*;

const ALL: [PowerAction; 7] = [
    PowerAction::Lock,
    PowerAction::Sleep,
    PowerAction::SignOut,
    PowerAction::Restart,
    PowerAction::ShutDown,
    PowerAction::UpdateRestart,
    PowerAction::UpdateShutDown,
];

#[test]
fn actions_with_their_own_api_have_no_shutdown_flags() {
    for fast in [false, true] {
        for a in [PowerAction::Lock, PowerAction::Sleep, PowerAction::SignOut] {
            assert_eq!(shutdown_flags(a, fast), None, "{a:?} fast={fast}");
        }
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
fn no_action_forces_anything_or_shortens_the_grace() {
    let banned = SHUTDOWN_FORCE_SELF.0 | SHUTDOWN_FORCE_OTHERS.0 | SHUTDOWN_GRACE_OVERRIDE.0;
    for a in ALL {
        for fast in [false, true] {
            if let Some(flags) = shutdown_flags(a, fast) {
                assert_eq!(flags & banned, 0, "{a:?} fast={fast}");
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
            PowerAction::UpdateRestart | PowerAction::UpdateShutDown => hotfix,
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
fn shutdown_result_treats_the_two_already_coming_codes_as_done() {
    assert_eq!(shutdown_result(ERROR_SUCCESS), Ok(()));
    assert_eq!(shutdown_result(ERROR_SHUTDOWN_IN_PROGRESS), Ok(()));
    assert_eq!(shutdown_result(ERROR_SHUTDOWN_IS_SCHEDULED), Ok(()));
    assert!(shutdown_result(WIN32_ERROR(5)).is_err());
}

/// Read only: prints what this PC reports. Run with `--ignored --nocapture`.
#[test]
#[ignore = "reads system state"]
fn live_system_state() {
    println!("fast_startup = {}", fast_startup());
    println!("modern_standby = {}", modern_standby());
    println!("user_display_name = {:?}", user_display_name());
    println!(
        "display_name_ex = {:?}, user_name = {:?}",
        display_name_ex(),
        user_name()
    );
}
