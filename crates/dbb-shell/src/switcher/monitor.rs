//! Which monitor a window of the Alt+Tab list belongs to (`docs/window-switching.md` 3.1, 3.6): pure. The app reads
//! the monitor of each window from Windows (`MonitorFromWindow`, which gives a minimised window the monitor of its
//! rectangle from before it was minimised); the rule is here.

use crate::apps::SwitchEntry;

/// An `HMONITOR` as the app holds it.
pub type Monitor = isize;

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
