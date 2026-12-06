//! What an app's icon is drawn from, and what starts it: the dock's items, the window list's cards and the Alt+Tab cards
//! all take their `Target` from here.

use windows::Win32::Foundation::HWND;

use super::launch::Target;
use super::{identity, AppId, Hwnd};

/// The target an app identity alone gives; `None` for an identity that is only a process.
pub fn target_of(id: &AppId) -> Option<Target> {
    match id {
        AppId::Aumid(a) => Some(Target::from_aumid(a.clone())),
        AppId::Path(p) => Some(Target::from_path(p.clone())),
        AppId::Process(_) => None,
    }
}

/// What a running app with no pin can be started and drawn from: its identity, and the image of the process of `window`
/// when the identity has no path (an AUMID the apps folder does not list, Steam's `valve.steam.client`, has no icon there;
/// a process-only identity has no target at all).
pub fn running_target(id: &AppId, window: Option<Hwnd>) -> Option<Target> {
    with_image_path(target_of(id), || {
        let pid = identity::process_id(HWND(window? as *mut _));
        identity::image_path(pid)
    })
}

/// `target` with the path `image` gives when it has none. `image` is asked only then.
fn with_image_path(
    mut target: Option<Target>,
    image: impl FnOnce() -> Option<String>,
) -> Option<Target> {
    if target.as_ref().is_some_and(|t| t.path.is_some()) {
        return target;
    }
    match (&mut target, image()) {
        (Some(t), path) => t.path = path,
        (None, Some(path)) => target = Some(Target::from_path(path)),
        (None, None) => {}
    }
    target
}

#[cfg(test)]
mod tests;
