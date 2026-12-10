//! The keyboard layout item's logic that is not drawing (`docs/status-items-extra.md` 4): the text the bar shows, which
//! window the layout is read from, and the service that tells the app when the layout or the list changed.
//!
//! The work is `dbb_win::keyboard` (one STA thread that sleeps until the registry or the language bar says something).
//! Here [`start`] hands it the function that posts [`crate::msgs::WM_APP_KEYBOARD`]; nothing runs in between. The app
//! reads the layout of the app the user types in ([`last_foreground`], `dbb_win::keyboard::current`) on a foreground
//! change, on `HSHELL_LANGUAGE` ([`language_changed`]) and when the service reports.

use std::cell::Cell;
use std::time::Duration;

use dbb_config::KeyboardLabel;
use dbb_win::keyboard::{switch, Entry, Hkl, State};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, IsWindow,
    },
};

use switch::Method;

/// The most characters of a layout's name in the bar (`keyboard_label = name`); a longer one is cut with an ellipsis.
pub const NAME_CHARS: usize = 18;

/// The first re-read after a pick: the target thread applies the switch asynchronously (`docs/status-items-extra.md` 4.3).
const FIRST_READ_MS: u64 = 60;
/// The second one, measured from the pick, when the first saw no change.
const SECOND_READ_MS: u64 = 250;

thread_local! {
    /// The keyboard popover is open (set by its `opened` and `closed`): the app wakes the popup on a keyboard change only
    /// then (UI thread).
    static POPOVER: Cell<bool> = const { Cell::new(false) };

    /// The last foreground window that is not ours, as [`last_foreground`] saw it (UI thread).
    static FRONT: Cell<isize> = const { Cell::new(0) };
}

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

/// The keyboard popover opened or closed. UI thread.
pub fn set_popover(open: bool) {
    POPOVER.set(open);
}

/// The keyboard popover is open: a layout or list change has something to redraw. UI thread.
pub fn popover_open() -> bool {
    POPOVER.get()
}

/// The shell hook's `HSHELL_LANGUAGE`: a layout was switched or loaded. The list is read again shortly (a layout was
/// loaded) and the app reads the layout of the front app. Nothing while the service does not run.
pub fn language_changed() {
    if dbb_win::keyboard::running() {
        dbb_win::keyboard::refresh_soon();
        crate::msgs::post_keyboard();
    }
}

/// `WM_SETTINGCHANGE` with `SPI_SETTHREADLOCALINPUTSETTINGS`: the mode (per window or global) is read again, with the list
/// (it is part of the published state, so a change reaches the app through `WM_APP_KEYBOARD`). Nothing while the service does
/// not run.
pub fn input_settings_changed() {
    dbb_win::keyboard::refresh_soon();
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

/// The window the layout is read from now: [`next_foreground`] over the foreground window of the system. Kept for
/// [`front`].
pub fn last_foreground(last: isize) -> isize {
    // SAFETY: plain call; no foreground window gives a null handle.
    let fg = unsafe { GetForegroundWindow() };
    let next = next_foreground(last, fg.0 as isize, is_ours(fg));
    FRONT.set(next);
    next
}

/// The window of another program the user came from (the last one [`last_foreground`] saw, checked against the
/// foreground window now): what a pick of the keyboard popover switches. `0` for none. UI thread.
pub fn front() -> isize {
    last_foreground(FRONT.get())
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

// --- a pick of the popover ---------------------------------------------------------------------------------------

/// Which re-read of a pick runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// 60 ms after the pick.
    First,
    /// 250 ms after the pick, when the first saw no change.
    Second,
}

/// What follows a re-read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Followup {
    /// The layout changed, or cannot be read any more (the window is gone): nothing more.
    Done,
    /// No change yet: the second re-read follows.
    Wait,
    /// No change after the second one, and the target is elevated in global mode: try this method once.
    Retry(Method),
    /// No change and nothing more to try.
    GiveUp,
}

/// Whether a re-read ends the follow-up: the layout `now` differs from the one `before` the pick, or it could not be
/// read (the window or its thread is gone, nothing to judge).
pub fn settled(before: Option<Hkl>, now: Option<Hkl>) -> bool {
    now.is_none() || now != before
}

/// What follows the re-read of `stage` (`docs/status-items-extra.md` 4.3 row 5, 4.5): a second read after the first
/// saw no change, then `switch::retry` (an elevated window that dropped the post).
pub fn after_reread(
    stage: Stage,
    settled: bool,
    (first, per_window, elevated): (Method, bool, bool),
) -> Followup {
    match (stage, settled) {
        (_, true) => Followup::Done,
        (Stage::First, false) => Followup::Wait,
        (Stage::Second, false) => {
            switch::retry(first, per_window, elevated).map_or(Followup::GiveUp, Followup::Retry)
        }
    }
}

/// What the re-reads of one pick need.
struct Followed {
    target: isize,
    entry: Entry,
    before: Option<Hkl>,
    how: (Method, bool, bool),
}

/// Hands the pick over with `apply`: the method of the first try, and when that fails for an elevated target in global
/// mode (UIPI refuses the post at once, `ERROR_ACCESS_DENIED`) `switch::retry`'s method right away. Gives the method
/// that was handed over, or the error of the last try.
pub fn hand_over(
    mut apply: impl FnMut(Method) -> Result<(), String>,
    (first, per_window, elevated): (Method, bool, bool),
) -> Result<Method, String> {
    match apply(first) {
        Ok(()) => Ok(first),
        Err(e) => match switch::retry(first, per_window, elevated) {
            Some(next) => {
                log::debug!("keyboard: {first:?} refused ({e}); trying {next:?}");
                apply(next).map(|()| next)
            }
            None => Err(e),
        },
    }
}

/// Switches the app of window `target` (the one the user came from, never one of ours) to `entry`. A target that is
/// gone is replaced by the window in front now. The switch is handed over now ([`hand_over`]); the re-reads at 60 and
/// 250 ms run on a one-shot thread of their own, each posting `WM_APP_KEYBOARD` so the app reads the layout again (no
/// timer, no polling).
pub fn pick(target: isize, entry: &Entry, per_window: bool) {
    // SAFETY: a plain call; a null or stale handle answers false.
    let gone = target == 0 || !unsafe { IsWindow(Some(HWND(target as *mut _))) }.as_bool();
    let target = if gone { front() } else { target };
    if target == 0 {
        log::debug!("keyboard: no window to switch");
        return;
    }
    let window = HWND(target as *mut _);
    let elevated = crate::apps::admin::is_elevated_window(target);
    let before = dbb_win::keyboard::current(window);
    let how = (switch::choose(entry.kind, per_window), per_window, elevated);
    let first = match hand_over(|m| switch::apply(window, entry, m), how) {
        Ok(applied) => applied,
        Err(e) => {
            log::warn!("keyboard: {} not switched: {e}", entry.code);
            return;
        }
    };
    let followed = Followed {
        target,
        entry: entry.clone(),
        before,
        how: (first, per_window, elevated),
    };
    let spawned = std::thread::Builder::new()
        .name("keyboard-reread".into())
        .spawn(move || reread_after_pick(&followed));
    if let Err(e) = spawned {
        log::warn!("keyboard: re-read thread: {e}");
        crate::msgs::post_keyboard();
    }
}

/// The one-shot thread of a pick: sleeps to 60 ms, reads, posts; sleeps to 250 ms when nothing changed, reads, posts, and
/// tries `switch::retry`'s method once when there is one.
fn reread_after_pick(f: &Followed) {
    let window = HWND(f.target as *mut _);
    let mut stage = Stage::First;
    let mut at = 0;
    loop {
        let due = match stage {
            Stage::First => FIRST_READ_MS,
            Stage::Second => SECOND_READ_MS,
        };
        std::thread::sleep(Duration::from_millis(due - at));
        at = due;
        let now = dbb_win::keyboard::current(window);
        crate::msgs::post_keyboard();
        match after_reread(stage, settled(f.before, now), f.how) {
            Followup::Done => return,
            Followup::Wait => stage = Stage::Second,
            Followup::GiveUp => {
                log::debug!(
                    "keyboard: {} not taken by a window of class {} (mode {:?})",
                    f.entry.code,
                    class_of(window),
                    f.how.0
                );
                return;
            }
            Followup::Retry(method) => {
                if let Err(e) = switch::apply(window, &f.entry, method) {
                    log::debug!("keyboard: retry {method:?}: {e}");
                    return;
                }
                std::thread::sleep(Duration::from_millis(FIRST_READ_MS));
                crate::msgs::post_keyboard();
                return;
            }
        }
    }
}

/// The window class of `window`, for the one `debug` line of a switch that had no effect.
fn class_of(window: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: plain call into a buffer that outlives it.
    let len = unsafe { GetClassNameW(window, &mut buf) };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

#[cfg(test)]
mod tests;
