//! Pending launches: an app started by a click on our dock or menus comes to the front when its first window shows up.
//!
//! Our input windows are `WS_EX_NOACTIVATE`, so this process is never the foreground process, and Windows only lets a
//! launched process take the foreground when its launcher could. Apps that start through a stub (Squirrel's
//! `Update.exe --processStart`) then open their window behind the user's current one. The click is recorded
//! ([`note_click`], with the foreground window and the tick of that moment); when the tracker sees the first new
//! window of that app within [`PENDING_MS`] it brings it forward, unless the user went elsewhere in between
//! ([`Pending::foreground`]). The entry then stays "raised" until its deadline, so a main window that follows a splash
//! screen is brought forward too, as long as the app still has the foreground (or nobody does).
//!
//! [`Pending`] is pure (events in, decisions out, the caller passes `now`); only the click registry is shared state.

use std::sync::Mutex;
use std::time::Instant;

use windows::Win32::{
    System::SystemInformation::GetTickCount, UI::WindowsAndMessaging::GetForegroundWindow,
};

use super::{AppId, Ms};

/// How long after the click a window of the app still counts as the result of the launch.
pub const PENDING_MS: Ms = 30_000;

/// More clicks than this between two tracker turns drop the oldest.
const MAX_CLICKS: usize = 16;

/// Input within this long after the click still counts as the click itself (the mouse moves a little when it is released).
pub const INPUT_GRACE_MS: u32 = 300;

/// Whether the last input of the system (`GetLastInputInfo`, in `GetTickCount` ticks) came after the click at tick
/// `click`: the user went on typing or moving the mouse elsewhere, so the click no longer entitles us to the
/// foreground. 32-bit ticks wrap every 49 days; the difference is read as signed.
pub fn input_after_click(last_input: u32, click: u32) -> bool {
    last_input.wrapping_sub(click) as i32 > INPUT_GRACE_MS as i32
}

/// What holds the foreground now, as the tracker sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Front {
    /// Nobody (or a window that is gone).
    Empty,
    /// One of our windows: a menu or a popover the user has open.
    Ours,
    /// Another app's window, with every identity it is known by (its tracked app, its process image).
    Other(Vec<AppId>),
}

/// What [`Pending::window`] decided about a new window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Not part of a launch (or not to be raised): nothing to do.
    Ignore,
    /// Bring the window forward and stop the bounce of these identities; `click` is the tick of the click.
    Raise { ids: Vec<AppId>, click: u32 },
    /// The launch's window exists, but is not raised (it starts minimised, or a menu of ours is open): stop the bounce.
    Seen(Vec<AppId>),
}

#[derive(Debug)]
struct Entry {
    /// Every identity the launched app can show up as (pin AUMID, pin path, ...).
    ids: Vec<AppId>,
    at: Ms,
    /// The foreground window when the user clicked (`0`: none, or one of ours). Staying there, or moving to a window
    /// of the launched app, keeps the launch; any other window in front ends it.
    window: isize,
    /// `GetTickCount` of the click.
    tick: u32,
    /// A window was brought forward already; later windows of the app follow only while it keeps the foreground.
    raised: bool,
}

impl Entry {
    fn knows(&self, who: &[AppId]) -> bool {
        who.iter().any(|w| self.ids.contains(w))
    }
}

/// The launches that wait for their first window.
#[derive(Debug, Default)]
pub struct Pending {
    entries: Vec<Entry>,
}

impl Pending {
    /// A launch was clicked at `now`, with `window` in front and `tick` as `GetTickCount`. Clicking the same app again
    /// restarts its wait.
    pub fn start(&mut self, ids: Vec<AppId>, now: Ms, window: isize, tick: u32) {
        if ids.is_empty() {
            return;
        }
        self.entries
            .retain(|e| !e.ids.iter().any(|i| ids.contains(i)));
        self.entries.push(Entry {
            ids,
            at: now,
            window,
            tick,
            raised: false,
        });
    }

    /// A new window of `app` counts at `now`, with `front` holding the foreground.
    ///
    /// - The first window of the launch is raised ([`Verdict::Raise`]); the entry stays, marked raised.
    /// - Later windows of the app are raised only while the foreground is still the app's, or nobody's.
    /// - A minimised first window (the app chose to start in the tray) ends the launch without raising anything.
    /// - With one of our own windows in front (the user's menu or popover), nothing is raised: it would close it. The
    ///   entry stays, so a later window is raised once the popover is gone.
    pub fn window(&mut self, app: &AppId, minimized: bool, now: Ms, front: &Front) -> Verdict {
        let Some(i) = self
            .entries
            .iter()
            .position(|e| e.ids.contains(app) && now.saturating_sub(e.at) <= PENDING_MS)
        else {
            return Verdict::Ignore;
        };
        let entry = &mut self.entries[i];
        if entry.raised {
            let follows = match front {
                Front::Empty => true,
                Front::Ours => false,
                Front::Other(who) => entry.knows(who),
            };
            return if follows && !minimized {
                Verdict::Raise {
                    ids: entry.ids.clone(),
                    click: entry.tick,
                }
            } else {
                Verdict::Ignore
            };
        }
        if minimized {
            return Verdict::Seen(self.entries.swap_remove(i).ids);
        }
        if *front == Front::Ours {
            return Verdict::Seen(entry.ids.clone());
        }
        entry.raised = true;
        Verdict::Raise {
            ids: entry.ids.clone(),
            click: entry.tick,
        }
    }

    /// The foreground changed to window `h`. `ours`: it is one of our own windows (a menu, a popover): nothing ends.
    /// `who`: the identities of the new foreground window; when one belongs to any waiting launch (the app raised
    /// itself, or showed a splash screen), nothing ends either. Otherwise the launches end whose click-time foreground
    /// is another window: the user moved on. Staying in, or going back to, the window the click happened over is not
    /// moving on.
    pub fn foreground(&mut self, h: isize, ours: bool, who: &[AppId]) {
        if ours || self.entries.iter().any(|e| e.knows(who)) {
            return;
        }
        self.entries.retain(|e| e.window != 0 && e.window == h);
    }

    /// Nothing waits.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Ends the launches whose time is up.
    pub fn expire(&mut self, now: Ms) {
        self.entries
            .retain(|e| now.saturating_sub(e.at) <= PENDING_MS);
    }

    /// Ends the launches of these identities (the launch itself failed).
    pub fn cancel(&mut self, ids: &[AppId]) {
        self.entries
            .retain(|e| !e.ids.iter().any(|i| ids.contains(i)));
    }

    /// When the oldest launch ends, for the one-shot timer; `None` when nothing waits.
    pub fn next_deadline(&self) -> Option<Ms> {
        self.entries.iter().map(|e| e.at + PENDING_MS + 1).min()
    }
}

/// A click that started a launch.
pub struct Click {
    pub ids: Vec<AppId>,
    pub at: Instant,
    /// The foreground window at the click (`0`: none).
    pub window: isize,
    /// `GetTickCount` at the click.
    pub tick: u32,
}

/// Clicks that started a launch and wait for the tracker (a click may come from any thread of ours).
static CLICKS: Mutex<Vec<Click>> = Mutex::new(Vec::new());

/// Records that the user just started a launch of an app that shows up under one of `ids`. Call it after the click
/// has settled its own foreground (a menu gives the foreground back before it reports its pick).
pub fn note_click(ids: Vec<AppId>) {
    if ids.is_empty() {
        return;
    }
    // SAFETY: plain calls without preconditions.
    let (window, tick) = unsafe { (GetForegroundWindow().0 as isize, GetTickCount()) };
    let mut clicks = CLICKS.lock().unwrap_or_else(|e| e.into_inner());
    if clicks.len() >= MAX_CLICKS {
        clicks.remove(0);
    }
    clicks.push(Click {
        ids,
        at: Instant::now(),
        window,
        tick,
    });
}

/// The clicks since the last call.
pub fn take_clicks() -> Vec<Click> {
    std::mem::take(&mut *CLICKS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The launch of `ids` failed: its clicks and waits end.
pub fn cancel(ids: &[AppId]) {
    CLICKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|c| !c.ids.iter().any(|i| ids.contains(i)));
    CANCELLED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .extend(ids.iter().cloned());
}

/// Failed launches the tracker has not heard of yet.
static CANCELLED: Mutex<Vec<AppId>> = Mutex::new(Vec::new());

/// The identities of the launches that failed since the last call.
pub fn take_cancelled() -> Vec<AppId> {
    std::mem::take(&mut *CANCELLED.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = r"c:\a\a.exe";
    const B: &str = r"c:\b\b.exe";
    /// The window the user was in at the click.
    const USER: isize = 0x100;

    fn id(path: &str) -> AppId {
        AppId::from_path(path).unwrap()
    }

    fn pending(ids: Vec<AppId>, at: Ms) -> Pending {
        let mut p = Pending::default();
        p.start(ids, at, USER, 5_000);
        p
    }

    fn raise(path: &str) -> Verdict {
        Verdict::Raise {
            ids: vec![id(path)],
            click: 5_000,
        }
    }

    fn user() -> Front {
        Front::Other(vec![id(r"c:\user\editor.exe")])
    }

    #[test]
    fn the_first_window_of_the_app_within_the_time_is_raised() {
        let mut p = pending(vec![id(A)], 1_000);
        assert_eq!(p.window(&id(A), false, 4_000, &user()), raise(A));
        assert_eq!(p.window(&id(B), false, 4_000, &user()), Verdict::Ignore);
    }

    #[test]
    fn another_apps_window_is_ignored_and_the_launch_keeps_waiting() {
        let mut p = pending(vec![id(A)], 0);
        assert_eq!(p.window(&id(B), false, 100, &user()), Verdict::Ignore);
        assert_eq!(p.window(&id(A), false, 200, &user()), raise(A));
    }

    #[test]
    fn any_of_the_identities_of_the_launch_matches() {
        let aumid = AppId::from_aumid("Com.Squirrel.Discord").unwrap();
        let mut p = pending(vec![aumid.clone(), id(r"c:\u\discord\update.exe")], 0);
        assert!(matches!(
            p.window(&aumid, false, 10, &user()),
            Verdict::Raise { .. }
        ));
    }

    #[test]
    fn a_squirrel_window_matches_the_pin_of_its_stub() {
        // The pin points at the stub; the window runs from the versioned folder.
        let pin = id(r"C:\Users\Me\AppData\Local\DiscordCanary\DiscordCanary.exe");
        let window = id(r"C:\Users\Me\AppData\Local\DiscordCanary\app-1.0.9271\DiscordCanary.exe");
        let mut p = pending(vec![pin], 0);
        assert!(matches!(
            p.window(&window, false, 2_000, &user()),
            Verdict::Raise { .. }
        ));
    }

    #[test]
    fn a_splash_that_counts_is_raised_and_the_main_window_after_it_too() {
        let mut p = pending(vec![id(A)], 0);
        assert_eq!(p.window(&id(A), false, 1_000, &user()), raise(A));
        // The splash took the foreground (or our raise did): the app is in front.
        let app = Front::Other(vec![id(A)]);
        assert_eq!(p.window(&id(A), false, 3_000, &app), raise(A));
        // Nobody in front (the splash closed): still raised.
        assert_eq!(p.window(&id(A), false, 3_100, &Front::Empty), raise(A));
    }

    #[test]
    fn a_later_window_is_not_raised_once_the_user_is_elsewhere_or_in_a_menu() {
        let mut p = pending(vec![id(A)], 0);
        assert_eq!(p.window(&id(A), false, 1_000, &user()), raise(A));
        assert_eq!(p.window(&id(A), false, 3_000, &user()), Verdict::Ignore);
        assert_eq!(
            p.window(&id(A), false, 3_000, &Front::Ours),
            Verdict::Ignore
        );
        // Ignored windows do not end the wait: the app coming back to the front lets the next one through.
        assert_eq!(
            p.window(&id(A), false, 4_000, &Front::Other(vec![id(A)])),
            raise(A)
        );
    }

    #[test]
    fn a_splash_that_does_not_count_activates_itself_and_the_main_window_is_raised() {
        let mut p = pending(vec![id(A)], 0);
        // The splash (a tool window, never tracked) comes to the front by itself: its process is the launched app's.
        p.foreground(0x200, false, &[id(A)]);
        assert_eq!(
            p.window(&id(A), false, 2_000, &Front::Other(vec![id(A)])),
            raise(A)
        );
    }

    #[test]
    fn a_window_of_one_pending_app_ends_no_launch() {
        let mut p = pending(vec![id(A)], 0);
        p.start(vec![id(B)], 0, USER, 5_000);
        p.foreground(0x200, false, &[id(A)]);
        assert_eq!(
            p.window(&id(B), false, 100, &user()),
            raise(B),
            "app A in front does not cancel app B"
        );
        assert_eq!(p.window(&id(A), false, 100, &user()), raise(A));
    }

    #[test]
    fn the_user_moving_on_ends_the_launch_but_our_own_windows_and_the_click_window_do_not() {
        let other = [id(r"c:\user\browser.exe")];
        let mut p = pending(vec![id(A)], 0);
        p.foreground(0x300, true, &[]);
        p.foreground(USER, false, &[id(r"c:\user\editor.exe")]);
        assert_eq!(
            p.window(&id(A), false, 100, &user()),
            raise(A),
            "a menu in front and the click window change nothing"
        );
        let mut p = pending(vec![id(A)], 0);
        p.foreground(0x400, false, &other);
        assert_eq!(p.window(&id(A), false, 100, &user()), Verdict::Ignore);
        assert_eq!(p.next_deadline(), None);
    }

    #[test]
    fn a_menu_launch_survives_the_menu_giving_the_foreground_back() {
        // The popup restored the user's window (USER) before the launch was noted: the click stores USER, and the
        // activation of USER that follows ends nothing; a matching window is still raised.
        let mut p = pending(vec![id(A)], 0);
        p.foreground(USER, false, &[id(r"c:\user\editor.exe")]);
        p.foreground(USER, false, &[id(r"c:\user\editor.exe")]);
        assert_eq!(p.window(&id(A), false, 1_500, &user()), raise(A));
    }

    #[test]
    fn a_launch_without_a_click_window_ends_on_the_first_other_foreground() {
        let mut p = Pending::default();
        p.start(vec![id(A)], 0, 0, 5_000);
        p.foreground(0x400, false, &[id(r"c:\user\browser.exe")]);
        assert_eq!(p.next_deadline(), None);
    }

    #[test]
    fn a_popover_in_front_keeps_the_launch_but_raises_nothing() {
        let mut p = pending(vec![id(A)], 0);
        assert_eq!(
            p.window(&id(A), false, 1_000, &Front::Ours),
            Verdict::Seen(vec![id(A)])
        );
        assert!(p.next_deadline().is_some(), "the entry stays");
        // The popover closed, the user's window is back: the next window of the app is raised.
        assert_eq!(p.window(&id(A), false, 2_000, &user()), raise(A));
    }

    #[test]
    fn the_time_limit_ends_the_launch() {
        let mut p = pending(vec![id(A)], 1_000);
        assert_eq!(p.next_deadline(), Some(1_000 + PENDING_MS + 1));
        // Not yet expired at exactly the limit; a window then still counts.
        let mut q = pending(vec![id(A)], 1_000);
        assert!(matches!(
            q.window(&id(A), false, 1_000 + PENDING_MS, &user()),
            Verdict::Raise { .. }
        ));
        // A window after the limit does not, even when no timer ran.
        assert_eq!(
            p.window(&id(A), false, 1_000 + PENDING_MS + 1, &user()),
            Verdict::Ignore
        );
        let mut p = pending(vec![id(A)], 1_000);
        p.expire(1_000 + PENDING_MS);
        assert!(p.next_deadline().is_some());
        p.expire(1_000 + PENDING_MS + 1);
        assert_eq!(p.next_deadline(), None);
    }

    #[test]
    fn a_window_that_starts_minimised_ends_the_launch_without_raising_it() {
        let mut p = pending(vec![id(A)], 0);
        assert_eq!(
            p.window(&id(A), true, 100, &user()),
            Verdict::Seen(vec![id(A)])
        );
        assert_eq!(p.window(&id(A), false, 200, &user()), Verdict::Ignore);
    }

    #[test]
    fn a_second_click_restarts_the_wait_and_a_launch_without_identity_is_not_kept() {
        let mut p = pending(vec![id(A)], 0);
        p.start(vec![id(A)], 20_000, USER, 5_000);
        assert_eq!(p.next_deadline(), Some(20_000 + PENDING_MS + 1));
        p.start(Vec::new(), 0, USER, 5_000);
        assert_eq!(p.next_deadline(), Some(20_000 + PENDING_MS + 1));
    }

    #[test]
    fn a_failed_launch_is_cancelled() {
        let mut p = pending(vec![id(A)], 0);
        p.start(vec![id(B)], 0, USER, 5_000);
        p.cancel(&[id(A)]);
        assert_eq!(p.window(&id(A), false, 100, &user()), Verdict::Ignore);
        assert_eq!(p.window(&id(B), false, 100, &user()), raise(B));
    }

    #[test]
    fn input_after_the_click_is_told_from_the_click_itself() {
        assert!(!input_after_click(5_000, 5_000));
        assert!(!input_after_click(4_000, 5_000), "older input");
        assert!(
            !input_after_click(5_000 + INPUT_GRACE_MS, 5_000),
            "the release of the mouse"
        );
        assert!(input_after_click(5_000 + INPUT_GRACE_MS + 1, 5_000));
        // The tick count wrapped between the click and the input.
        assert!(input_after_click(1_000, u32::MAX - 1_000));
        assert!(
            !input_after_click(u32::MAX - 1_000, 1_000),
            "input from before the wrap"
        );
    }

    /// One test for the shared registries (tests run in parallel).
    #[test]
    fn clicks_wait_for_the_tracker_and_a_failed_launch_takes_its_click_back() {
        let _ = take_clicks();
        let _ = take_cancelled();
        note_click(vec![id(A)]);
        note_click(Vec::new());
        let taken = take_clicks();
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].ids, vec![id(A)]);
        assert!(take_clicks().is_empty());
        note_click(vec![id(A)]);
        cancel(&[id(A)]);
        assert!(take_clicks().is_empty());
        assert_eq!(take_cancelled(), vec![id(A)]);
        assert!(take_cancelled().is_empty());
    }
}
