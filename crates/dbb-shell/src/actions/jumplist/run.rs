//! Starts a task.

use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        System::Com::{CoCreateInstance, CLSCTX_LOCAL_SERVER},
        UI::Shell::{ApplicationActivationManager, IApplicationActivationManager, AO_NONE},
    },
};

use super::Task;
use crate::actions::exec::shell_execute;

/// Runs the task; `true` when it was started. A link with an AUMID and no target file (a packaged app) goes through
/// `IApplicationActivationManager::ActivateApplication` with the link's arguments; any other link is a `ShellExecute`
/// of its target with its arguments and working directory. COM must be initialised on the calling thread.
pub(in crate::actions) fn run(task: &Task) -> bool {
    match (task.path.as_deref(), task.aumid.as_deref()) {
        (Some(path), _) => shell_execute(path, task.args.as_deref(), task.dir.as_deref()),
        (None, Some(aumid)) => activate(aumid, task.args.as_deref()),
        (None, None) => false,
    }
}

fn activate(aumid: &str, args: Option<&str>) -> bool {
    let aumid = HSTRING::from(aumid);
    let args = HSTRING::from(args.unwrap_or(""));
    // SAFETY: the strings outlive the call; the manager is released at the end of this function.
    let result = unsafe {
        CoCreateInstance::<_, IApplicationActivationManager>(
            &ApplicationActivationManager,
            None,
            CLSCTX_LOCAL_SERVER,
        )
        .and_then(|m| m.ActivateApplication(&aumid, PCWSTR(args.as_ptr()), AO_NONE))
    };
    match result {
        Ok(_pid) => true,
        Err(e) => {
            log::warn!("New window: ActivateApplication({aumid}): {e}");
            false
        }
    }
}
