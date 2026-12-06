//! The decisions behind the optional behaviours of a [`Content`](super::Content) (plain glass, hidden glass, the Alt
//! keys), pure except for the one thread-local that tells the window procedure which window takes the Alt keys.

use std::cell::Cell;

/// The refraction setting a popup window is given: the app's setting, unless the content keeps option B
/// ([`super::Content::refracts`] false).
pub(super) fn refraction_setting(setting: bool, refracts: bool) -> bool {
    setting && refracts
}

/// What to do with the visible (glass) window of a popup level when the content is asked to be laid out again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GlassStep {
    /// Paint and draw the content (the glass shows as it always did).
    Draw,
    /// Paint and draw, then show the glass window again (it was taken off the screen by `Hide`).
    Reveal,
    /// Draw nothing (the glass was never drawn), the glass window stays as it is: empty, so nothing is visible.
    Skip,
    /// Take the glass window off the screen: it was drawn and the content wants it hidden now.
    Hide,
}

/// `was`: the glass was hidden by the previous layout. `now`: [`super::Content::glass_hidden`]. `shown`: the level is on
/// screen already.
pub(super) fn glass_step(was: bool, now: bool, shown: bool) -> GlassStep {
    match (was, now) {
        (false, false) => GlassStep::Draw,
        (true, false) => GlassStep::Reveal,
        (true, true) => GlassStep::Skip,
        (false, true) if shown => GlassStep::Hide,
        (false, true) => GlassStep::Skip,
    }
}

thread_local! {
    /// The input window whose popup takes the Alt keys (`Content::wants_alt_keys`), 0: none. The window procedure reads
    /// it for every key message, so it is a plain cell and never the host list (which may be borrowed then).
    static ALT_KEYS: Cell<isize> = const { Cell::new(0) };
}

/// The popup of the input window `window` takes the Alt keys from now on (until [`stop_alt_keys`]).
pub(super) fn start_alt_keys(window: isize) {
    ALT_KEYS.set(window);
}

/// `window` stops taking the Alt keys (a window that never did leaves the cell alone).
pub(super) fn stop_alt_keys(window: isize) {
    if ALT_KEYS.get() == window {
        ALT_KEYS.set(0);
    }
}

/// The input window `window` takes the Alt keys.
pub(super) fn takes_alt_keys(window: isize) -> bool {
    window != 0 && ALT_KEYS.get() == window
}

#[cfg(test)]
mod tests;
