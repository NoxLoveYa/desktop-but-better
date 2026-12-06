//! The Alt+Tab switcher (`docs/window-switching.md` 3): a low-level keyboard hook on a thread of its own, the pure
//! machine that decides which keys are ours, the rules for when the hook exists, and the overlay the app opens on the
//! hook's posts (`app::switch` is the wiring).
//!
//! * [`session`]: the selection and what each input does to it. Pure.
//! * [`overlay`]: the `popup::Content` that shows the cards and carries out the session's decisions.
//! * [`keys`]: the machine (key events in, swallow and a post to the UI out), the post encoding. Pure.
//! * [`trace`]: the one log line of a session.
//! * [`fgkey`]: the unassigned key the UI sends over a fullscreen app (opt-in) so Windows lets the overlay and the switch
//!   take the foreground; its budget and its log part.
//! * [`rules`]: what to do to the hook to match the wish, when a WinEvent means Windows' switcher ran, raw event to
//!   machine input. Pure.
//! * [`life`]: when the thread runs and when the hook is installed ([`Gate`]), at most one thread. Pure.
//! * [`hook`]: the thread, the hook procedure, the WinEvent hooks.
//! * [`Switcher`]: what the app holds. Setters take the facts (the setting, a fullscreen app in front, a locked
//!   session) and start, stop and tell the thread; nothing waits and nothing polls.
//!
//! The thread posts to the app window ([`WM_APP_SWITCH`] for key commands, [`WM_APP_SWITCH_HOOK`] for its own life).
//! The app answers a session with [`ack`] (it took it) and [`end`] (it closed it, for any reason).

mod fgkey;
mod hook;
mod keys;
mod life;
pub mod overlay;
#[cfg(test)]
mod replay;
mod rules;
pub mod session;
mod trace;

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

pub use hook::{
    ack, end, fullscreen_mask_in, keys_in_fullscreen, send_mask_key, set_front_fullscreen, Options,
    EV_ENDED, EV_READY,
};
pub use keys::{Cmd, Post};
pub use life::Gate;

use life::{Act, Life};

/// A key command of the hook: `wParam` and `lParam` decode with [`Post::decode`]. Never coalesced.
pub const WM_APP_SWITCH: u32 = WM_APP + 0x80;
/// The hook thread's life: `wParam` = its generation, `lParam` = [`EV_READY`] or [`EV_ENDED`]. Pass both to
/// [`Switcher::on_thread_event`]. Never coalesced.
pub const WM_APP_SWITCH_HOOK: u32 = WM_APP + 0x81;

/// Whether keys may be sent over a fullscreen app (the hook's mask key, the overlay's keys, the dock's): the owner's
/// `switcher.in_fullscreen`, which counts only while the switcher is on (`switcher.enabled`).
pub fn keys_allowed(enabled: bool, in_fullscreen: bool) -> bool {
    enabled && in_fullscreen
}

/// The switcher's hook thread and the facts that decide it. One per process: the hook's state is process wide.
pub struct Switcher {
    life: Life,
    gate: Gate,
    handle: Option<hook::Handle>,
    opts: Options,
}

impl Switcher {
    /// Nothing runs until [`set_wanted`](Self::set_wanted)`(true)`.
    pub fn new() -> Self {
        Self::with_options(Options::default())
    }

    /// As [`new`](Self::new) with the thread's options (tests: no hook, events to a channel).
    pub fn with_options(opts: Options) -> Self {
        Self {
            life: Life::new(),
            gate: Gate::default(),
            handle: None,
            opts,
        }
    }

    /// `switcher.enabled` and not locked. On: the thread starts. Off: it ends, and the hook goes with it.
    pub fn set_wanted(&mut self, wanted: bool) {
        if self.gate.wanted != wanted {
            let before = self.gate;
            self.gate.wanted = wanted;
            self.update(before);
        }
    }

    /// A fullscreen app is (no longer) in front. Over one, the hook is removed unless
    /// [`set_in_fullscreen`](Self::set_in_fullscreen) is on.
    ///
    /// The hook also reads the fact, to send no key (the menu mask key) while a fullscreen app is in front, hook or not,
    /// unless [`set_in_fullscreen`](Self::set_in_fullscreen) is on.
    pub fn set_fullscreen(&mut self, fullscreen: bool) {
        set_front_fullscreen(fullscreen);
        if self.gate.fullscreen != fullscreen {
            let before = self.gate;
            self.gate.fullscreen = fullscreen;
            self.update(before);
        }
    }

    /// `switcher.in_fullscreen` as [`keys_allowed`] decided: the hook stays over a fullscreen app, and the switcher may
    /// send its unassigned key there (the mask key, and the keys of [`fgkey`]).
    pub fn set_in_fullscreen(&mut self, in_fullscreen: bool) {
        hook::set_keys_in_fullscreen(in_fullscreen);
        if self.gate.in_fullscreen != in_fullscreen {
            let before = self.gate;
            self.gate.in_fullscreen = in_fullscreen;
            self.update(before);
        }
    }

    /// Install the hook again: Windows may have removed it silently over a long stall. Call on session unlock, resume
    /// from sleep and a display change. Does nothing while the hook is not wanted.
    pub fn reinstall(&mut self) {
        self.reap();
        if let Some(h) = &self.handle {
            h.reinstall();
        }
    }

    /// The thread said something ([`WM_APP_SWITCH_HOOK`]): `gen` and `ev` ([`EV_READY`] or [`EV_ENDED`]).
    pub fn on_thread_event(&mut self, gen: u64, ev: u32) {
        match ev {
            EV_READY => {
                self.life.on_ready(gen);
            }
            EV_ENDED => self.ended(gen),
            _ => {}
        }
    }

    /// The thread is (or is about to be) gone: the app ends. Does not wait.
    pub fn stop(&mut self) {
        self.set_wanted(false);
    }

    /// The thread exists (running, or asked to end and not yet gone).
    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.life.alive()
    }

    /// The facts as they are now.
    #[cfg(test)]
    pub fn gate(&self) -> Gate {
        self.gate
    }

    fn update(&mut self, before: Gate) {
        self.reap();
        if let Some(act) = self.life.sync(self.gate.wanted) {
            self.perform(act);
        }
        let hook = self.gate.hook();
        if let Some(h) = &self.handle {
            h.set_hook(hook);
        }
        if hook != before.hook() {
            log::info!("switcher hook: {}", describe(&self.gate));
        }
    }

    fn perform(&mut self, act: Act) {
        match act {
            Act::Spawn { gen } => match hook::spawn(gen, self.opts.clone(), self.gate.hook()) {
                Ok(h) => self.handle = Some(h),
                Err(e) => {
                    log::warn!("{e}; Windows' Alt+Tab stays");
                    self.life.spawn_failed();
                }
            },
            Act::Quit => {
                if let Some(h) = &self.handle {
                    h.quit();
                }
            }
        }
    }

    /// A thread that finished whose `EV_ENDED` never came (the post failed) is taken as ended.
    fn reap(&mut self) {
        if self.life.alive() && self.handle.as_ref().is_some_and(|h| h.finished()) {
            let gen = self.life.gen();
            self.ended(gen);
        }
    }

    fn ended(&mut self, gen: u64) {
        let ended = self.life.on_ended(gen, self.gate.wanted);
        if ended.old {
            return;
        }
        self.handle = None;
        if ended.unexpected {
            log::warn!("switcher hook: the thread ended by itself; Windows' Alt+Tab stays until the setting is changed");
        }
        if let Some(act) = ended.act {
            self.perform(act);
        }
    }
}

impl Default for Switcher {
    fn default() -> Self {
        Self::new()
    }
}

/// What the hook is, in words of the log (`switcher hook: uninstalled (fullscreen front)`).
fn describe(gate: &Gate) -> &'static str {
    match (gate.hook(), gate.wanted, gate.fullscreen) {
        (true, _, _) => "installed",
        (false, false, _) => "uninstalled (not wanted)",
        (false, true, true) => "uninstalled (fullscreen front)",
        (false, true, false) => "uninstalled",
    }
}

#[cfg(test)]
mod tests;
