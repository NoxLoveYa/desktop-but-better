//! Which monitor a window of the Alt+Tab list belongs to (`docs/window-switching.md` 3.1, 3.6): pure. The app reads
//! the facts from Windows (the monitor of a window, the restore rectangle of a minimised one); the rules are here.

use crate::apps::SwitchEntry;
use crate::bar::Rect;

/// An `HMONITOR` as the app holds it.
pub type Monitor = isize;

/// The screen point in the middle of a minimised window's restore rectangle. `rect` is `rcNormalPosition` of
/// `GetWindowPlacement`, in workspace coordinates: (0, 0) is the corner of the work area, not of the screen. `offset` is
/// the work area's corner minus the monitor's corner (what the taskbar of the primary monitor takes at its left and top).
pub fn restore_point(rect: Rect, offset: (i32, i32)) -> (i32, i32) {
    (
        (rect.left + rect.right) / 2 + offset.0,
        (rect.top + rect.bottom) / 2 + offset.1,
    )
}

/// The windows of `entries` that are on `target`, in their order. `home` says which monitor a window is on (`None`: it
/// could not be read; such a window stays in the list, so it can still be reached).
pub fn keep_on(
    entries: Vec<SwitchEntry>,
    target: Monitor,
    mut home: impl FnMut(&SwitchEntry) -> Option<Monitor>,
) -> Vec<SwitchEntry> {
    entries
        .into_iter()
        .filter(|e| home(e).is_none_or(|m| m == target))
        .collect()
}

#[cfg(test)]
mod tests;
