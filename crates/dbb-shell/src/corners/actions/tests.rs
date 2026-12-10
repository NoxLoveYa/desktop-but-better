use super::StepKind as S;
use super::*;

fn facts() -> Facts {
    Facts {
        launcher_enabled: true,
        fullscreen: false,
        allow_synthetic: true,
        screensaver_configured: true,
    }
}

fn plan_with(action: CornerAction, f: impl FnOnce(&mut Facts)) -> Vec<StepKind> {
    let mut facts = facts();
    f(&mut facts);
    plan(action, &facts)
}

#[test]
fn none_does_nothing() {
    assert!(plan(CornerAction::None, &facts()).is_empty());
}

#[test]
fn launcher_follows_the_launcher_setting() {
    assert_eq!(plan(CornerAction::Launcher, &facts()), [S::LauncherStart]);
    let off = plan_with(CornerAction::Launcher, |f| f.launcher_enabled = false);
    assert_eq!(off, [S::WindowsStart]);
}

#[test]
fn launcher_never_sends_keys() {
    let f = |f: &mut Facts| f.allow_synthetic = true;
    assert_eq!(plan_with(CornerAction::Launcher, f), [S::LauncherStart]);
}

#[test]
fn task_view_has_the_key_fallback_only_when_allowed() {
    assert_eq!(
        plan(CornerAction::TaskView, &facts()),
        [S::TaskView, S::TaskViewKeys]
    );
    let off = plan_with(CornerAction::TaskView, |f| f.allow_synthetic = false);
    assert_eq!(off, [S::TaskView]);
}

#[test]
fn action_center_has_the_key_fallback_only_when_allowed() {
    assert_eq!(
        plan(CornerAction::ActionCenter, &facts()),
        [S::ActionCenter, S::ActionCenterKeys]
    );
    let off = plan_with(CornerAction::ActionCenter, |f| f.allow_synthetic = false);
    assert_eq!(off, [S::ActionCenter]);
}

#[test]
fn no_key_fallback_over_a_fullscreen_app() {
    for action in [CornerAction::TaskView, CornerAction::ActionCenter] {
        let steps = plan_with(action, |f| f.fullscreen = true);
        assert_eq!(steps.len(), 1, "{action:?}");
        assert!(!steps[0].is_fallback());
    }
}

#[test]
fn plain_actions_are_one_step() {
    assert_eq!(
        plan(CornerAction::ShowDesktop, &facts()),
        [S::ToggleDesktop]
    );
    assert_eq!(plan(CornerAction::Lock, &facts()), [S::Lock]);
    assert_eq!(plan(CornerAction::Screensaver, &facts()), [S::Screensaver]);
}

#[test]
fn unconfigured_screensaver_does_nothing() {
    let steps = plan_with(CornerAction::Screensaver, |f| {
        f.screensaver_configured = false
    });
    assert!(steps.is_empty());
}

#[test]
fn only_keys_are_fallbacks_and_only_shell_calls_are_slow() {
    let all = [
        S::LauncherStart,
        S::WindowsStart,
        S::TaskView,
        S::TaskViewKeys,
        S::ToggleDesktop,
        S::Lock,
        S::Screensaver,
        S::ActionCenter,
        S::ActionCenterKeys,
    ];
    let fallbacks: Vec<_> = all.into_iter().filter(|s| s.is_fallback()).collect();
    assert_eq!(fallbacks, [S::TaskViewKeys, S::ActionCenterKeys]);
    let slow: Vec<_> = all.into_iter().filter(|s| s.is_slow()).collect();
    assert_eq!(
        slow,
        [
            S::TaskView,
            S::TaskViewKeys,
            S::ToggleDesktop,
            S::ActionCenter,
            S::ActionCenterKeys
        ]
    );
}

#[test]
fn screensaver_check_over_fake_registry_values() {
    let scr = Some("C:\\Windows\\System32\\Mystify.scr");
    assert!(screensaver_configured(true, scr));
    assert!(!screensaver_configured(false, scr), "switch off");
    assert!(!screensaver_configured(true, None), "no SCRNSAVE.EXE");
    assert!(!screensaver_configured(true, Some("")), "empty value");
    assert!(!screensaver_configured(true, Some("  \t")), "blank value");
    assert!(!screensaver_configured(false, None));
}

#[test]
fn a_fallback_runs_only_after_a_failure() {
    let steps = plan(CornerAction::TaskView, &facts());
    let ok = execute(CornerAction::TaskView, &steps, |_| Ok(()));
    assert_eq!(ok, [S::TaskView], "the documented way worked");
    let failed = execute(CornerAction::TaskView, &steps, |s| match s {
        S::TaskView => Err("no".into()),
        _ => Ok(()),
    });
    assert_eq!(failed, [S::TaskView, S::TaskViewKeys]);
}

#[test]
fn a_failed_fallback_stops_there() {
    let steps = plan(CornerAction::ActionCenter, &facts());
    let ran = execute(CornerAction::ActionCenter, &steps, |_| Err("no".into()));
    assert_eq!(ran, [S::ActionCenter, S::ActionCenterKeys]);
}
