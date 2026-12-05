//! Pending launches: an app started by a click on our dock or menus comes to the front when its first window shows up.
//!
//! Our input windows are `WS_EX_NOACTIVATE`, so this process is never the foreground process, and Windows only lets a
//! launched process take the foreground when its launcher could. Apps that start through a stub (Squirrel's
//! `Update.exe --processStart`) then open their window behind the user's current one. The click is recorded
//! ([`note_click`]); when the tracker sees the first new window of that app within [`PENDING_MS`] it brings it forward,
//! unless the user went elsewhere in between ([`Pending::foreground`]).
//!
//! [`Pending`] is pure (events in, decisions out, the caller passes `now`); only the click registry is shared state.

use std::sync::Mutex;
use std::time::Instant;

use super::{AppId, Ms};

/// How long after the click a window of the app still counts as the result of the launch.
pub const PENDING_MS: Ms = 30_000;

/// More clicks than this between two tracker turns drop the oldest.
const MAX_CLICKS: usize = 16;

#[derive(Debug)]
struct Entry {
    /// Every identity the launched app can show up as (pin AUMID, pin path, ...).
    ids: Vec<AppId>,
    at: Ms,
}

/// The launches that wait for their first window.
#[derive(Debug, Default)]
pub struct Pending {
    entries: Vec<Entry>,
}

impl Pending {
    /// A launch was clicked at `now`. Clicking the same app again restarts its wait.
    pub fn start(&mut self, ids: Vec<AppId>, now: Ms) {
        if ids.is_empty() {
            return;
        }
        self.entries.retain(|e| !e.ids.iter().any(|i| ids.contains(i)));
        self.entries.push(Entry { ids, at: now });
    }

    /// A new window of `app` counts at `now`. `Some(ids)` (the identities the launch was started with): bring this
    /// window forward; the launch is over. A minimised window (the app chose to start in the tray) ends the launch
    /// without activating anything.
    pub fn window(&mut self, app: &AppId, minimized: bool, now: Ms) -> Option<Vec<AppId>> {
        let i = self.entries.iter().position(|e| e.ids.contains(app) && now.saturating_sub(e.at) <= PENDING_MS)?;
        let entry = self.entries.swap_remove(i);
        (!minimized).then_some(entry.ids)
    }

    /// The foreground changed. `ours`: it is one of our own windows (a dock, a bar, a menu), the launches keep
    /// waiting. Anything else in front means the user moved on, or the launched app took the foreground itself: every
    /// launch ends.
    pub fn foreground(&mut self, ours: bool) {
        if !ours {
            self.entries.clear();
        }
    }

    /// Ends the launches whose time is up.
    pub fn expire(&mut self, now: Ms) {
        self.entries.retain(|e| now.saturating_sub(e.at) <= PENDING_MS);
    }

    /// When the oldest launch ends, for the one-shot timer; `None` when nothing waits.
    pub fn next_deadline(&self) -> Option<Ms> {
        self.entries.iter().map(|e| e.at + PENDING_MS + 1).min()
    }
}

/// Clicks that started a launch and wait for the tracker (a click may come from any thread of ours).
static CLICKS: Mutex<Vec<(Vec<AppId>, Instant)>> = Mutex::new(Vec::new());

/// Records that the user just started a launch of an app that shows up under one of `ids`.
pub fn note_click(ids: Vec<AppId>) {
    if ids.is_empty() {
        return;
    }
    let mut clicks = CLICKS.lock().unwrap_or_else(|e| e.into_inner());
    if clicks.len() >= MAX_CLICKS {
        clicks.remove(0);
    }
    clicks.push((ids, Instant::now()));
}

/// The clicks since the last call.
pub fn take_clicks() -> Vec<(Vec<AppId>, Instant)> {
    std::mem::take(&mut *CLICKS.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(path: &str) -> AppId {
        AppId::from_path(path).unwrap()
    }

    fn pending(ids: Vec<AppId>, at: Ms) -> Pending {
        let mut p = Pending::default();
        p.start(ids, at);
        p
    }

    #[test]
    fn the_first_window_of_the_app_within_the_time_is_activated_once() {
        let mut p = pending(vec![id(r"c:\a\a.exe")], 1_000);
        assert_eq!(p.window(&id(r"c:\a\a.exe"), false, 4_000), Some(vec![id(r"c:\a\a.exe")]));
        assert_eq!(p.window(&id(r"c:\a\a.exe"), false, 4_100), None, "a second window is not ours to raise");
        assert_eq!(p.next_deadline(), None);
    }

    #[test]
    fn another_apps_window_is_ignored_and_the_launch_keeps_waiting() {
        let mut p = pending(vec![id(r"c:\a\a.exe")], 0);
        assert_eq!(p.window(&id(r"c:\b\b.exe"), false, 100), None);
        assert!(p.window(&id(r"c:\a\a.exe"), false, 200).is_some());
    }

    #[test]
    fn any_of_the_identities_of_the_launch_matches() {
        let aumid = AppId::from_aumid("Com.Squirrel.Discord").unwrap();
        let mut p = pending(vec![aumid.clone(), id(r"c:\u\discord\update.exe")], 0);
        assert!(p.window(&aumid, false, 10).is_some());
    }

    #[test]
    fn a_squirrel_window_matches_the_pin_of_its_stub() {
        // The pin points at the stub; the window runs from the versioned folder.
        let pin = id(r"C:\Users\Me\AppData\Local\DiscordCanary\DiscordCanary.exe");
        let window = id(r"C:\Users\Me\AppData\Local\DiscordCanary\app-1.0.9271\DiscordCanary.exe");
        let mut p = pending(vec![pin], 0);
        assert!(p.window(&window, false, 2_000).is_some());
    }

    #[test]
    fn the_user_moving_on_ends_the_launch_but_our_own_windows_do_not() {
        let mut p = pending(vec![id(r"c:\a\a.exe")], 0);
        p.foreground(true);
        assert!(p.window(&id(r"c:\a\a.exe"), false, 100).is_some(), "a menu or a dock in front changes nothing");
        let mut p = pending(vec![id(r"c:\a\a.exe")], 0);
        p.foreground(false);
        assert_eq!(p.window(&id(r"c:\a\a.exe"), false, 100), None);
        assert_eq!(p.next_deadline(), None);
    }

    #[test]
    fn the_time_limit_ends_the_launch() {
        let mut p = pending(vec![id(r"c:\a\a.exe")], 1_000);
        assert_eq!(p.next_deadline(), Some(1_000 + PENDING_MS + 1));
        // Not yet expired at exactly the limit; a window then still counts.
        let mut q = pending(vec![id(r"c:\a\a.exe")], 1_000);
        assert!(q.window(&id(r"c:\a\a.exe"), false, 1_000 + PENDING_MS).is_some());
        // A window after the limit does not, even when no timer ran.
        assert_eq!(p.window(&id(r"c:\a\a.exe"), false, 1_000 + PENDING_MS + 1), None);
        let mut p = pending(vec![id(r"c:\a\a.exe")], 1_000);
        p.expire(1_000 + PENDING_MS);
        assert!(p.next_deadline().is_some());
        p.expire(1_000 + PENDING_MS + 1);
        assert_eq!(p.next_deadline(), None);
    }

    #[test]
    fn a_window_that_starts_minimised_ends_the_launch_without_raising_it() {
        let mut p = pending(vec![id(r"c:\a\a.exe")], 0);
        assert_eq!(p.window(&id(r"c:\a\a.exe"), true, 100), None);
        assert_eq!(p.window(&id(r"c:\a\a.exe"), false, 200), None);
    }

    #[test]
    fn a_second_click_restarts_the_wait_and_a_launch_without_identity_is_not_kept() {
        let mut p = pending(vec![id(r"c:\a\a.exe")], 0);
        p.start(vec![id(r"c:\a\a.exe")], 20_000);
        assert_eq!(p.next_deadline(), Some(20_000 + PENDING_MS + 1));
        p.start(Vec::new(), 0);
        assert_eq!(p.next_deadline(), Some(20_000 + PENDING_MS + 1));
    }

    #[test]
    fn clicks_wait_for_the_tracker_and_are_taken_once() {
        let _ = take_clicks();
        note_click(vec![id(r"c:\a\a.exe")]);
        note_click(Vec::new());
        let taken = take_clicks();
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].0, vec![id(r"c:\a\a.exe")]);
        assert!(take_clicks().is_empty());
    }
}
