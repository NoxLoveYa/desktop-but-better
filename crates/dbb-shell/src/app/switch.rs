//! The Alt+Tab switcher in the app (`docs/window-switching.md` 3.3, 3.4, 3.7): the facts that decide the keyboard hook
//! (the setting, a locked session, a fullscreen app in front), the hook's posts, and the overlay's opening.
//!
//! The hook thread posts [`crate::switcher::WM_APP_SWITCH`]; an `Open` makes the overlay (a popup) and the other commands
//! go to the open popup as keys (`overlay::key_of`). The overlay ends the session itself when it closes. Nothing polls:
//! every input is a message or a setting that changed.

use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow};

use super::App;
use crate::apps::icons;
use crate::apps::{focus, Delta, SwitchEntry};
use crate::monitors::MonitorDesc;
use crate::popup;
use crate::switcher::overlay::{self, Hooks, Overlay, Params};
use crate::switcher::session::{self, Opening};
use crate::switcher::{Cmd, Post, Switcher};

/// `wParam` of `WM_WTSSESSION_CHANGE`: the session locked (7) or unlocked (8).
const WTS_SESSION_LOCK: usize = 7;
const WTS_SESSION_UNLOCK: usize = 8;

/// `switcher.enabled` and the session is not locked: the hook thread runs.
pub(super) fn wanted(enabled: bool, locked: bool) -> bool {
    enabled && !locked
}

/// `launcher.enabled` and `launcher.win_key` and the session is not locked: the launcher's Win key machine is wanted (it
/// is active unless a fullscreen app is in front or Sticky Keys is on, `switcher::LauncherGate`).
pub(super) fn launcher_wanted(setting: bool, locked: bool) -> bool {
    setting && !locked
}

/// What a session change does to the switcher.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SessionEffect {
    /// The session is locked (`Some(true)`) or unlocked (`Some(false)`); `None`: no change.
    pub locked: Option<bool>,
    /// Windows may have removed the hook during the stall: install it again.
    pub reinstall: bool,
}

/// The effect of `wParam` of `WM_WTSSESSION_CHANGE`: lock and unlock move the wish, unlock and every reconnect or logon
/// (`refraction_triggers::is_retry_event`) install the hook again.
pub(super) fn session_effect(wparam: usize) -> SessionEffect {
    SessionEffect {
        locked: match wparam {
            WTS_SESSION_LOCK => Some(true),
            WTS_SESSION_UNLOCK => Some(false),
            _ => None,
        },
        reinstall: crate::refraction_triggers::is_retry_event(wparam),
    }
}

/// Whether the front window is a fullscreen app: the state of the monitor of the foreground window (`front`, its
/// `HMONITOR`). `judged[i]` is the fullscreen state of `monitors[i]`. No foreground monitor: no fullscreen app in front.
pub(super) fn front_fullscreen(
    monitors: &[MonitorDesc],
    judged: &[bool],
    front: Option<isize>,
) -> bool {
    let Some(front) = front else { return false };
    monitors
        .iter()
        .zip(judged)
        .find(|(m, _)| m.handle == front)
        .is_some_and(|(_, fullscreen)| *fullscreen)
}

/// What the log says when the fullscreen fact of the foreground monitor changed (`docs/start-launcher.md` 11.6 D7): the
/// launcher's Win key machine stands down over a fullscreen app, so Windows' Start answers the Win key there, unless
/// `in_fullscreen` (`launcher.in_fullscreen`, with the launcher and its Win key on): it then stays active and says so.
pub(super) fn fullscreen_note(was: bool, now: bool, in_fullscreen: bool) -> Option<&'static str> {
    match (was, now, in_fullscreen) {
        (false, true, true) => {
            Some("launcher stays active over the fullscreen app (launcher.in_fullscreen)")
        }
        (false, true, false) => {
            Some("launcher inactive (fullscreen app in front): the Win key is Windows'")
        }
        (true, false, false) => Some("launcher active again (no fullscreen app in front)"),
        _ => None,
    }
}

/// The switcher's state in the app.
pub(super) struct SwitchState {
    hook: Switcher,
    /// `switcher.enabled`.
    enabled: bool,
    /// The session is locked (the hook thread is not wanted then).
    locked: bool,
    /// `launcher.enabled && launcher.win_key`.
    launcher: bool,
    /// `launcher.in_fullscreen` as the setting says (it counts only while `launcher` is on).
    launcher_in_fullscreen: bool,
    /// A fullscreen app is in front (the last judgement), for the log line of a change.
    fullscreen: bool,
}

impl SwitchState {
    pub(super) fn new() -> Self {
        Self::with_hook(Switcher::new())
    }

    pub(super) fn with_hook(hook: Switcher) -> Self {
        Self {
            hook,
            enabled: false,
            locked: false,
            launcher: false,
            launcher_in_fullscreen: false,
            fullscreen: false,
        }
    }

    /// The settings `launcher.enabled && launcher.win_key`: the one keyboard hook also serves the launcher's Win key
    /// machine, which is not active over a fullscreen app (unless [`set_launcher_in_fullscreen`](Self::set_launcher_in_fullscreen)),
    /// with the session locked or with Sticky Keys on.
    pub(super) fn set_launcher(&mut self, setting: bool) {
        self.launcher = setting;
        self.hook
            .set_launcher_in_fullscreen(self.launcher_over_fullscreen());
        self.hook
            .set_launcher(launcher_wanted(setting, self.locked));
    }

    /// The setting `launcher.in_fullscreen`: the Win machine also takes the key over a fullscreen app. It counts only
    /// while the launcher and its Win key are on.
    pub(super) fn set_launcher_in_fullscreen(&mut self, setting: bool) {
        self.launcher_in_fullscreen = setting;
        self.hook
            .set_launcher_in_fullscreen(self.launcher_over_fullscreen());
    }

    /// The Win machine is asked to stay active over a fullscreen app.
    fn launcher_over_fullscreen(&self) -> bool {
        self.launcher && self.launcher_in_fullscreen
    }

    /// The settings: `switcher.enabled` and `switcher.in_fullscreen` (which counts only with the switcher on).
    pub(super) fn set_settings(&mut self, enabled: bool, in_fullscreen: bool) {
        self.enabled = enabled;
        self.hook
            .set_in_fullscreen(crate::switcher::keys_allowed(enabled, in_fullscreen));
        self.hook.set_wanted(wanted(enabled, self.locked));
    }

    /// The session locked or unlocked.
    pub(super) fn set_locked(&mut self, locked: bool) {
        self.locked = locked;
        self.hook.set_wanted(wanted(self.enabled, locked));
        self.hook
            .set_launcher(launcher_wanted(self.launcher, locked));
    }

    /// A session change message.
    pub(super) fn on_session(&mut self, wparam: usize) {
        let effect = session_effect(wparam);
        if let Some(locked) = effect.locked {
            self.set_locked(locked);
        }
        if effect.reinstall {
            self.hook.reinstall();
        }
    }

    /// The fullscreen state of every monitor was judged again.
    pub(super) fn on_judged(
        &mut self,
        monitors: &[MonitorDesc],
        judged: &[bool],
        front: Option<isize>,
    ) {
        let fullscreen = front_fullscreen(monitors, judged, front);
        let was = std::mem::replace(&mut self.fullscreen, fullscreen);
        let note = fullscreen_note(was, fullscreen, self.launcher_over_fullscreen());
        if let Some(note) = note.filter(|_| self.launcher) {
            log::info!("{note}");
        }
        self.hook.set_fullscreen(fullscreen);
    }

    /// The thread said something (`WM_APP_SWITCH_HOOK`).
    pub(super) fn on_thread_event(&mut self, gen: u64, ev: u32) {
        self.hook.on_thread_event(gen, ev);
    }

    /// Resume from sleep, a display change: Windows may have dropped the hook.
    pub(super) fn reinstall(&mut self) {
        self.hook.reinstall();
    }

    /// Sticky Keys was switched on or off (`WM_SETTINGCHANGE`, `SPI_SETSTICKYKEYS`): the launcher's gate reads it again.
    pub(super) fn refresh_sticky(&mut self) {
        self.hook.refresh_sticky();
    }

    /// The app ends: the thread is asked to end (nothing waits).
    pub(super) fn stop(&mut self) {
        self.hook.stop();
    }
}

/// The `HMONITOR` of the foreground window, `None` when there is none.
fn foreground_monitor() -> Option<isize> {
    // SAFETY: plain calls; a window that is gone makes `MonitorFromWindow` answer the nearest monitor.
    unsafe {
        let fg = GetForegroundWindow();
        (!fg.0.is_null()).then(|| MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST).0 as isize)
    }
}

fn monitor_info(monitor: HMONITOR) -> Option<MONITORINFO> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a live local with its size set.
    unsafe { GetMonitorInfoW(monitor, &mut info) }
        .as_bool()
        .then_some(info)
}

/// The monitor the switcher opens on, the one under the cursor (`GetCursorPos`, the nearest monitor when it is on none;
/// the primary one when it cannot be read), and a point in the middle of it.
fn open_monitor() -> (isize, (i32, i32)) {
    let mut p = POINT::default();
    // SAFETY: plain calls with live locals.
    let monitor = unsafe {
        // Unread: the point stays (0, 0), the primary monitor's corner.
        let _ = GetCursorPos(&mut p);
        MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST)
    };
    let at = monitor_info(monitor).map_or((p.x, p.y), |info| {
        let r = info.rcMonitor;
        ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
    });
    (monitor.0 as isize, at)
}

/// The cursor position, `(i32::MIN, i32::MIN)` when it cannot be read (no move then equals it).
fn cursor_pos() -> (i32, i32) {
    let mut p = POINT::default();
    // SAFETY: a plain call with a live local.
    match unsafe { GetCursorPos(&mut p) } {
        Ok(()) => (p.x, p.y),
        Err(_) => (i32::MIN, i32::MIN),
    }
}

impl App {
    /// `switcher.*` changed (or the app starts): the hook follows the settings; one that is off while an overlay is open
    /// closes it.
    pub(super) fn sync_switcher(&mut self) {
        let s = &self.settings.switcher;
        self.switch.set_settings(s.enabled, s.in_fullscreen);
        if !s.enabled && overlay::active_session().is_some() {
            popup::dismiss();
        }
    }

    /// The fullscreen state of every monitor was judged (`judged[i]` for `self.monitors[i]`): the hook follows the
    /// foreground window's monitor.
    pub(super) fn feed_switcher(&mut self, judged: &[bool]) {
        self.switch
            .on_judged(&self.monitors, judged, foreground_monitor());
    }

    /// A session change (lock, unlock, reconnect).
    pub(super) fn on_switch_session(&mut self, wparam: usize) {
        self.switch.on_session(wparam);
    }

    /// Sticky Keys was switched (`WM_APP_STICKY_KEYS`): the launcher's gate reads it again.
    pub(super) fn switch_refresh_sticky(&mut self) {
        self.switch.refresh_sticky();
    }

    /// Resume from sleep and display changes.
    pub(super) fn reinstall_switcher(&mut self) {
        self.switch.reinstall();
    }

    /// `WM_APP_SWITCH_HOOK`: the hook thread's life.
    pub(super) fn on_switch_hook(&mut self, gen: u64, ev: u32) {
        self.switch.on_thread_event(gen, ev);
    }

    /// `WM_APP_SWITCH`: a command of the hook.
    pub(super) fn on_switch(&mut self, wparam: usize, lparam: isize) {
        let Some(post) = Post::decode(wparam, lparam) else {
            return;
        };
        crate::trace::count("switch-cmd", post.session);
        match post.cmd {
            Cmd::Open { reverse } => self.switch_open(post, reverse),
            _ => {
                // A command of a session that is not the open one (it ended, a newer one began) is dropped, so a menu that
                // opened since never hears a stale key.
                if overlay::active_session() == Some(post.session) {
                    if post.cmd == Cmd::Commit {
                        overlay::note_commit(post.tick);
                    }
                    if let Some(vk) = overlay::key_of(post.cmd) {
                        popup::send_key(vk);
                    }
                } else if post.cmd == Cmd::Commit {
                    log::info!(
                        "switcher: Alt released for session {}, which has no overlay (the host closed it first, or it never opened)",
                        post.session
                    );
                }
            }
        }
    }

    /// The first Tab: take the session, and open the overlay unless it is stale or there is nothing to switch to.
    fn switch_open(&mut self, post: Post, reverse: bool) {
        // Taken whatever comes: the hook gives up on a session the UI does not take within `STALE_MS`.
        crate::switcher::ack(post.session);
        let age = now_tick().wrapping_sub(post.tick);
        let wanted = wanted(self.settings.switcher.enabled, self.switch.locked);
        // The overlay opens on the monitor under the cursor now; the list holds the windows of every monitor.
        let (monitor, point) = open_monitor();
        let entries = if wanted && !session::is_stale(age) {
            self.switch_entries()
        } else {
            Vec::new()
        };
        let opening = if wanted {
            session::admit(age, entries.len())
        } else {
            Opening::Empty
        };
        if opening != Opening::Go {
            log::info!(
                "switcher: session {} not shown ({opening:?}, Open taken after {age} ms, monitor {monitor:#x}, {} windows)",
                post.session,
                entries.len()
            );
            crate::switcher::end(post.session);
            return;
        }
        // A dock preview left open would stay over the overlay's monitor with nothing to end it.
        self.dock_ui.hover_close(&mut self.docks);
        if let Err(e) = self.open_overlay(post, age, reverse, entries, point) {
            log::warn!("switcher: session {}: {e}", post.session);
            crate::switcher::end(post.session);
        }
    }

    /// The windows of every monitor to switch between, most recent first, with their titles read now. The order is the
    /// model's, caught up with the window in front first: the activation event of the last switch may not be taken yet.
    fn switch_entries(&mut self) -> Vec<SwitchEntry> {
        let Some(tracker) = self.apps.as_mut() else {
            return Vec::new();
        };
        let mut delta = tracker.sync_foreground();
        delta.merge(tracker.refresh_titles());
        if delta.front {
            self.sync_fronts();
        }
        self.apps
            .as_ref()
            .map_or_else(Vec::new, |t| t.switch_list())
    }

    fn open_overlay(
        &mut self,
        post: Post,
        age: u32,
        reverse: bool,
        entries: Vec<SwitchEntry>,
        (x, y): (i32, i32),
    ) -> Result<(), String> {
        // Before the popup takes the foreground: the window the user was typing in.
        let front = focus::front_root();
        let (work, dpi) =
            popup::screen::work_area_at(x, y).ok_or("no monitor to open the switcher on")?;
        let look = self.popup_look(popup::Anchor::Point { x, y });
        let overlay = Overlay::new(
            Params {
                entries,
                front,
                reverse,
                id: post.session,
                work,
                dpi,
                cursor: cursor_pos(),
                open_tick: post.tick,
                age_ms: age,
            },
            icons::shared(),
            Hooks::real(),
        )
        .ok_or("nothing to switch to")?;
        let ctx = popup::Context {
            host: &self.host,
            look,
        };
        popup::open(&ctx, Box::new(overlay))
    }

    /// The window model changed: an open overlay takes the new list (a window came, went, changed its title).
    pub(super) fn on_switch_apps(&mut self, delta: Delta) {
        if !(delta.dock || delta.front) || overlay::active_session().is_none() {
            return;
        }
        if let Some(tracker) = &self.apps {
            overlay::push_list(tracker.switch_list());
            popup::content_changed();
        }
    }
}

pub(super) fn now_tick() -> u32 {
    // SAFETY: a plain call.
    unsafe { GetTickCount() }
}

#[cfg(test)]
mod tests;
