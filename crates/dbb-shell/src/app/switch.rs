//! The Alt+Tab switcher in the app (`docs/window-switching.md` 3.3, 3.4, 3.7): the facts that decide the keyboard hook
//! (the setting, a locked session, a fullscreen app in front), the hook's posts, and the overlay's opening.
//!
//! The hook thread posts [`crate::switcher::WM_APP_SWITCH`]; an `Open` makes the overlay (a popup) and the other commands
//! go to the open popup as keys (`overlay::key_of`). The overlay ends the session itself when it closes. Nothing polls:
//! every input is a message or a setting that changed.

use std::cell::RefCell;
use std::rc::Rc;

use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow};

use super::App;
use crate::apps::icons::{IconCache, Notify};
use crate::apps::{focus, Delta, SwitchEntry};
use crate::monitors::MonitorDesc;
use crate::popover::WM_APP_POPOVER_TIME;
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

/// The switcher's state in the app.
pub(super) struct SwitchState {
    hook: Switcher,
    /// `switcher.enabled`.
    enabled: bool,
    /// The session is locked (the hook thread is not wanted then).
    locked: bool,
    /// The icons of the cards, kept across sessions while the switcher is on.
    icons: Option<Rc<RefCell<IconCache>>>,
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
            icons: None,
        }
    }

    /// The settings: `switcher.enabled` and `switcher.in_fullscreen`.
    pub(super) fn set_settings(&mut self, enabled: bool, in_fullscreen: bool) {
        self.enabled = enabled;
        self.hook.set_in_fullscreen(in_fullscreen);
        self.hook.set_wanted(wanted(enabled, self.locked));
        if !enabled {
            self.icons = None;
        }
    }

    /// The session locked or unlocked.
    pub(super) fn set_locked(&mut self, locked: bool) {
        self.locked = locked;
        self.hook.set_wanted(wanted(self.enabled, locked));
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
        self.hook
            .set_fullscreen(front_fullscreen(monitors, judged, front));
    }

    /// The thread said something (`WM_APP_SWITCH_HOOK`).
    pub(super) fn on_thread_event(&mut self, gen: u64, ev: u32) {
        self.hook.on_thread_event(gen, ev);
    }

    /// Resume from sleep, a display change: Windows may have dropped the hook.
    pub(super) fn reinstall(&mut self) {
        self.hook.reinstall();
    }

    /// The app ends: the thread is asked to end (nothing waits).
    pub(super) fn stop(&mut self) {
        self.hook.stop();
    }

    /// The icon cache of the overlay, made on first use.
    fn icons(&mut self, app_hwnd: isize) -> Rc<RefCell<IconCache>> {
        self.icons
            .get_or_insert_with(|| {
                Rc::new(RefCell::new(IconCache::new(Notify {
                    hwnd: app_hwnd,
                    // The popup host's "time changed" reaches the overlay, which takes the icons that arrived.
                    msg: WM_APP_POPOVER_TIME,
                })))
            })
            .clone()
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

/// A point on the monitor the switcher opens on: the middle of the foreground window's monitor, else the cursor.
fn open_point() -> (i32, i32) {
    // SAFETY: plain calls with live locals.
    unsafe {
        let fg = GetForegroundWindow();
        if !fg.0.is_null() {
            let monitor = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                let r = info.rcMonitor;
                return ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            }
        }
        let mut p = POINT::default();
        if GetCursorPos(&mut p).is_ok() {
            return (p.x, p.y);
        }
    }
    (0, 0)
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
                    if let Some(vk) = overlay::key_of(post.cmd) {
                        popup::send_key(vk);
                    }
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
            log::debug!(
                "switcher: session {} not shown ({opening:?}, {age} ms old)",
                post.session
            );
            crate::switcher::end(post.session);
            return;
        }
        if let Err(e) = self.open_overlay(post.session, reverse, entries) {
            log::warn!("switcher: {e}");
            crate::switcher::end(post.session);
        }
    }

    /// The windows to switch between, most recent first, with their titles read now.
    fn switch_entries(&mut self) -> Vec<SwitchEntry> {
        let Some(tracker) = self.apps.as_mut() else {
            return Vec::new();
        };
        if tracker.refresh_titles().front {
            self.sync_fronts();
        }
        self.apps
            .as_ref()
            .map_or_else(Vec::new, |t| t.switch_list())
    }

    fn open_overlay(
        &mut self,
        id: u32,
        reverse: bool,
        entries: Vec<SwitchEntry>,
    ) -> Result<(), String> {
        // Before the popup takes the foreground: the window the user was typing in.
        let front = focus::front_root();
        let (x, y) = open_point();
        let (work, dpi) =
            popup::screen::work_area_at(x, y).ok_or("no monitor to open the switcher on")?;
        let look = self.popup_look(popup::Anchor::Point { x, y });
        let icons = self.switch.icons(self.hwnd.0 as isize);
        let overlay = Overlay::new(
            Params {
                entries,
                front,
                reverse,
                id,
                work,
                dpi,
                cursor: cursor_pos(),
            },
            icons,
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

fn now_tick() -> u32 {
    // SAFETY: a plain call.
    unsafe { GetTickCount() }
}

#[cfg(test)]
mod tests;
