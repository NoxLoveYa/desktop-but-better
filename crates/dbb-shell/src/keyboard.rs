//! The keyboard layout item's logic that is not drawing (`docs/status-items-extra.md` 4): the text the bar shows, which
//! window the layout is read from, and the service that tells the app when the layout or the list changed.
//!
//! The work is `dbb_win::keyboard` (one STA thread that sleeps until the registry or the language bar says something).
//! Here [`start`] hands it the function that posts [`crate::msgs::WM_APP_KEYBOARD`]; nothing runs in between. The app
//! reads the layout of the app the user types in ([`last_foreground`], `dbb_win::keyboard::current`) on a foreground
//! change, on `HSHELL_LANGUAGE` ([`language_changed`]) and when the service reports.

use dbb_config::KeyboardLabel;
use dbb_win::keyboard::{Entry, Hkl, State};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};

/// The most characters of a layout's name in the bar (`keyboard_label = name`); a longer one is cut with an ellipsis.
pub const NAME_CHARS: usize = 18;

/// Starts the keyboard service; its changes post `WM_APP_KEYBOARD` to the app window (both [`dbb_win::keyboard::Change`]
/// kinds: the list or the current layout). Harmless when it runs already.
pub fn start() {
    if let Err(e) = dbb_win::keyboard::start(|_| crate::msgs::post_keyboard()) {
        log::warn!("keyboard: {e}; the layout is not shown");
    }
}

/// Stops the keyboard service (the setting went off, or the UI leaves).
pub fn stop() {
    dbb_win::keyboard::stop();
}

/// The shell hook's `HSHELL_LANGUAGE`: a layout was switched or loaded. The list is read again shortly (a layout was
/// loaded) and the app reads the layout of the front app. Nothing while the service does not run.
pub fn language_changed() {
    if dbb_win::keyboard::running() {
        dbb_win::keyboard::refresh_soon();
        crate::msgs::post_keyboard();
    }
}

/// The window the layout is read from after a foreground event: `foreground` when it is a window of another program,
/// else `last` (our own windows, the popover the user clicked in, never decide what the bar shows). `0` for no window.
pub fn next_foreground(last: isize, foreground: isize, ours: bool) -> isize {
    if foreground != 0 && !ours {
        foreground
    } else {
        last
    }
}

/// The window the layout is read from now: [`next_foreground`] over the foreground window of the system.
pub fn last_foreground(last: isize) -> isize {
    // SAFETY: plain call; no foreground window gives a null handle.
    let fg = unsafe { GetForegroundWindow() };
    next_foreground(last, fg.0 as isize, is_ours(fg))
}

/// The window belongs to this process (a bar, a popover, the launcher).
fn is_ours(window: HWND) -> bool {
    let mut pid = 0u32;
    // SAFETY: plain call; `pid` outlives it; a null or gone window leaves it 0.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid == std::process::id()
}

/// The bar's text for the layout `hkl` of the front app, or `None` when the item is hidden (one input method or none: there
/// is nothing to switch to, `State::shown`). `hkl` `None`: the layout could not be read, the first entry stands in.
pub fn item_for(state: &State, hkl: Option<Hkl>, label: KeyboardLabel) -> Option<String> {
    if !state.shown() {
        return None;
    }
    let hkl = hkl.or_else(|| state.entries.first().map(|e| e.hkl))?;
    Some(match label {
        KeyboardLabel::Code => state.code_of(hkl),
        KeyboardLabel::Name => name_of(state, hkl),
    })
}

/// The name of the entry `hkl` stands for, cut at [`NAME_CHARS`]; the code when the entry has no name or is not in the list.
fn name_of(state: &State, hkl: Hkl) -> String {
    let entry: Option<&Entry> =
        dbb_win::keyboard::match_entry(&state.entries, hkl).map(|i| &state.entries[i]);
    match entry {
        Some(e) if !e.name.is_empty() => cut(&e.name),
        _ => state.code_of(hkl),
    }
}

/// `name` cut to [`NAME_CHARS`] characters with an ellipsis in place of the last one.
fn cut(name: &str) -> String {
    if name.chars().count() <= NAME_CHARS {
        return name.to_string();
    }
    let mut s: String = name.chars().take(NAME_CHARS - 1).collect();
    s.push('…');
    s
}

#[cfg(test)]
mod tests;
