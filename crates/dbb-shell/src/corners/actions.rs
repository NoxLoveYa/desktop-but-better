//! What a hot corner does when it fires (`docs/dock-extras.md` 6.5, 6.7). [`plan`] is pure: the corner's action and a few
//! facts in, the steps out. [`run`] gathers the facts and performs the steps with the calls of `actions::desktop`.
//!
//! A step that is a fallback (a synthetic Win key, decision D3) runs only when the step before it failed, and never over
//! a fullscreen app. A failed call is one `warn` with the action name; there are no retries.

use dbb_config::CornerAction;

use super::Fired;
use crate::actions::desktop;
use crate::bar::Rect;

/// One call of an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepKind {
    /// Our launcher on the corner's monitor.
    LauncherStart,
    /// Windows' Start (`SC_TASKLIST`), when our launcher is off.
    WindowsStart,
    TaskView,
    /// Fallback of [`StepKind::TaskView`]: Win+Tab.
    TaskViewKeys,
    ToggleDesktop,
    Lock,
    Screensaver,
    ActionCenter,
    /// Fallback of [`StepKind::ActionCenter`]: Win+N.
    ActionCenterKeys,
}

impl StepKind {
    /// A fallback runs only when the step before it failed.
    pub(crate) fn is_fallback(self) -> bool {
        matches!(self, Self::TaskViewKeys | Self::ActionCenterKeys)
    }

    /// The call may take a while (the shell is asked): it runs on a worker thread with an apartment.
    fn is_slow(self) -> bool {
        !matches!(
            self,
            Self::LauncherStart | Self::WindowsStart | Self::Lock | Self::Screensaver
        )
    }
}

/// What [`plan`] needs to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Facts {
    /// `launcher.enabled`.
    pub launcher_enabled: bool,
    /// A fullscreen app runs on some monitor: no synthetic key.
    pub fullscreen: bool,
    /// Decision D3: the synthetic key fallback is allowed.
    pub allow_synthetic: bool,
    /// [`screensaver_configured`].
    pub screensaver_configured: bool,
}

/// The steps of `action`, in order. Empty: nothing to do (`none`, or a screensaver that is not configured).
pub(crate) fn plan(action: CornerAction, facts: &Facts) -> Vec<StepKind> {
    use StepKind as S;
    let keys = facts.allow_synthetic && !facts.fullscreen;
    match action {
        CornerAction::None => Vec::new(),
        CornerAction::Launcher if facts.launcher_enabled => vec![S::LauncherStart],
        CornerAction::Launcher => vec![S::WindowsStart],
        CornerAction::TaskView if keys => vec![S::TaskView, S::TaskViewKeys],
        CornerAction::TaskView => vec![S::TaskView],
        CornerAction::ShowDesktop => vec![S::ToggleDesktop],
        CornerAction::Lock => vec![S::Lock],
        CornerAction::Screensaver if facts.screensaver_configured => vec![S::Screensaver],
        CornerAction::Screensaver => Vec::new(),
        CornerAction::ActionCenter if keys => vec![S::ActionCenter, S::ActionCenterKeys],
        CornerAction::ActionCenter => vec![S::ActionCenter],
    }
}

/// Whether a screensaver is set up: the system switch is on (`SPI_GETSCREENSAVEACTIVE`) and `SCRNSAVE.EXE` names a file.
pub(crate) fn screensaver_configured(active: bool, exe: Option<&str>) -> bool {
    active && exe.is_some_and(|e| !e.trim().is_empty())
}

/// What [`run`] needs from the app.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Context {
    /// `rcMonitor` of the corner's monitor (`Screen::rect` of `Fired::monitor`).
    pub monitor: Rect,
    /// `launcher.enabled` now.
    pub launcher_enabled: bool,
    /// A fullscreen app runs on **any** monitor (`Screen::fullscreen` of one of them): no synthetic key, the key goes to
    /// the foreground window wherever it is.
    pub fullscreen: bool,
}

/// Runs the action of a corner that fired. The quick calls (posts, lock) run here; calls into the shell run on a worker
/// thread, so the UI thread never waits.
pub(crate) fn run(fired: &Fired, ctx: &Context) {
    let facts = Facts {
        launcher_enabled: ctx.launcher_enabled,
        fullscreen: ctx.fullscreen,
        allow_synthetic: true,
        screensaver_configured: fired.action == CornerAction::Screensaver && {
            let (active, exe) = desktop::screensaver_state();
            screensaver_configured(active, exe.as_deref())
        },
    };
    let steps = plan(fired.action, &facts);
    if steps.is_empty() {
        if fired.action == CornerAction::Screensaver {
            log::info!("hot corner: no screensaver is configured; nothing to start");
        }
        return;
    }
    let (action, monitor) = (fired.action, ctx.monitor);
    if steps.iter().any(|s| s.is_slow()) {
        desktop::spawn_with_apartment(move || {
            execute(action, &steps, |s| call(s, monitor));
        });
    } else {
        execute(action, &steps, |s| call(s, monitor));
    }
}

/// Performs `steps` in order with `call`. A fallback runs only when the step before it failed; a failure that has a
/// fallback after it is an `info`, the last failure of an action is the one `warn`.
fn execute(
    action: CornerAction,
    steps: &[StepKind],
    mut call: impl FnMut(StepKind) -> Result<(), String>,
) -> Vec<StepKind> {
    let mut ran = Vec::new();
    let mut prev_failed = false;
    for (i, &step) in steps.iter().enumerate() {
        if step.is_fallback() && !prev_failed {
            continue;
        }
        ran.push(step);
        let result = call(step);
        prev_failed = result.is_err();
        let Err(why) = result else { continue };
        if steps.get(i + 1).is_some_and(|s| s.is_fallback()) {
            log::info!("hot corner {action:?}: {step:?} failed ({why}); trying the key fallback");
        } else {
            log::warn!("hot corner {action:?}: {step:?} failed: {why}");
        }
    }
    ran
}

fn call(step: StepKind, monitor: Rect) -> Result<(), String> {
    match step {
        StepKind::LauncherStart => desktop::launcher_start(monitor),
        StepKind::WindowsStart => desktop::windows_start(monitor),
        StepKind::TaskView => desktop::task_view(),
        StepKind::TaskViewKeys => desktop::win_tab(),
        StepKind::ToggleDesktop => desktop::toggle_desktop(),
        StepKind::Lock => desktop::lock(),
        StepKind::Screensaver => desktop::post_screensaver(),
        StepKind::ActionCenter => desktop::action_center(),
        StepKind::ActionCenterKeys => desktop::win_n(),
    }
}

#[cfg(test)]
mod tests;
