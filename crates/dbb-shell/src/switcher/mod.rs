//! The Alt+Tab switcher (`docs/window-switching.md` 3): a low-level keyboard hook on a thread of its own, the pure
//! machine that decides which keys are ours, the rules for when the hook exists, and the overlay the app opens on the
//! hook's posts (`app::switch` is the wiring).
//!
//! * [`session`]: the selection and what each input does to it. Pure.
//! * [`overlay`]: the `popup::Content` that shows the cards and carries out the session's decisions.
//! * [`keys`]: the machine (key events in, swallow and a post to the UI out), the post encoding. Pure.
//! * [`trace`]: the one log line of a session.
//! * [`rules`]: what to do to the hook to match the wish, when a WinEvent means Windows' switcher ran, raw event to
//!   machine input. Pure.
//! * [`life`]: when the thread runs and when the hook is installed ([`Gate`] for the switcher, [`LauncherGate`] for the
//!   launcher's Win key machine), at most one thread. Pure.
//! * [`hook`]: the thread, the hook procedure, the WinEvent hooks. One hook serves both the switcher and the launcher's
//!   Win key machine (`docs/start-launcher.md` 2.8); `hook` is also where the app reaches the launcher's side
//!   ([`WM_APP_LAUNCHER`], `set_launcher_panel_open`, `ack_launcher`, `flush_typeahead`, `decode_launcher`).
//! * [`Switcher`]: what the app holds. Setters take the facts (the setting, a fullscreen app in front, a locked
//!   session) and start, stop and tell the thread; nothing waits and nothing polls.
//!
//! The thread posts to the app window ([`WM_APP_SWITCH`] for key commands, [`WM_APP_SWITCH_HOOK`] for its own life).
//! The app answers a session with [`ack`] (it took it) and [`end`] (it closed it, for any reason).

pub(crate) mod hook;
mod keys;
mod life;
pub mod overlay;
#[cfg(test)]
mod replay;
mod rules;
pub mod session;
mod trace;

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

pub use hook::{ack, end, fullscreen_mask_in, set_front_fullscreen, Options, EV_ENDED, EV_READY};
pub use keys::{Cmd, Post};
pub use life::{Gate, LauncherGate};

use life::{active_flags, hook_wanted, thread_wanted, Act, Life};

/// A key command of the hook: `wParam` and `lParam` decode with [`Post::decode`]. Never coalesced.
pub const WM_APP_SWITCH: u32 = WM_APP + 0x80;
/// The hook thread's life: `wParam` = its generation, `lParam` = [`EV_READY`] or [`EV_ENDED`]. Pass both to
/// [`Switcher::on_thread_event`]. Never coalesced.
pub const WM_APP_SWITCH_HOOK: u32 = WM_APP + 0x81;
/// A command of the launcher's Win key machine, posted by the same hook thread: `wParam` and `lParam` decode with
/// [`decode_launcher`]. Never coalesced. The app answers an `Open` with [`ack_launcher`].
pub const WM_APP_LAUNCHER: u32 = WM_APP + 0x82;

/// Whether the switcher works over a fullscreen app (its keyboard hook stays, with its one mask key per Alt+Tab): the
/// owner's `switcher.in_fullscreen`, which counts only while the switcher is on (`switcher.enabled`). It does not limit
/// the activation ladder, which every dock click, window-list pick and switch runs over a fullscreen app too.
pub fn keys_allowed(enabled: bool, in_fullscreen: bool) -> bool {
    enabled && in_fullscreen
}

/// The switcher's hook thread and the facts that decide it. One per process: the hook's state is process wide.
pub struct Switcher {
    life: Life,
    gate: Gate,
    launcher: LauncherGate,
    /// Whether Sticky Keys is on, read where the launcher's gate is recomputed (never per key).
    sticky: fn() -> bool,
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
            launcher: LauncherGate::default(),
            sticky: hook::sticky_keys_on,
            handle: None,
            opts,
        }
    }

    /// As [`with_options`](Self::with_options) with Sticky Keys read by `sticky` (tests).
    #[cfg(test)]
    pub fn with_sticky(mut self, sticky: fn() -> bool) -> Self {
        self.sticky = sticky;
        self
    }

    /// `switcher.enabled` and not locked. On: the thread starts. Off: it ends, and the hook goes with it, unless the
    /// launcher wants it ([`set_launcher`](Self::set_launcher)).
    pub fn set_wanted(&mut self, wanted: bool) {
        if self.gate.wanted != wanted {
            let before = self.hook_now();
            self.gate.wanted = wanted;
            self.update(before);
        }
    }

    /// `launcher.enabled` and `launcher.win_key` and not locked. On: the thread runs and the hook is installed unless a
    /// fullscreen app is in front (and [`set_launcher_in_fullscreen`](Self::set_launcher_in_fullscreen) is off) or Sticky
    /// Keys is on (the Win machine is then inactive and Windows' Start stays).
    pub fn set_launcher(&mut self, on: bool) {
        if self.launcher.on != on {
            let before = self.hook_now();
            self.launcher.on = on;
            self.update(before);
        }
    }

    /// A fullscreen app is (no longer) in front. Over one, the hook is removed unless
    /// [`set_in_fullscreen`](Self::set_in_fullscreen) is on (for the switcher) or the launcher's
    /// [`set_launcher_in_fullscreen`](Self::set_launcher_in_fullscreen) is on.
    ///
    /// The hook also reads the fact, to send no key (the menu mask key) while a fullscreen app is in front, hook or not,
    /// unless [`set_in_fullscreen`](Self::set_in_fullscreen) is on.
    pub fn set_fullscreen(&mut self, fullscreen: bool) {
        set_front_fullscreen(fullscreen);
        if self.gate.fullscreen != fullscreen {
            let before = self.hook_now();
            self.gate.fullscreen = fullscreen;
            self.launcher.fullscreen = fullscreen;
            self.update(before);
        }
    }

    /// `launcher.in_fullscreen` (with the launcher and its Win key on): the Win machine stays active over a fullscreen
    /// app, which also keeps the hook installed there, and its Win mask key and type-ahead replay go to the game's
    /// foreground too. Off: the machine is inactive over one and Windows' Start answers.
    pub fn set_launcher_in_fullscreen(&mut self, in_fullscreen: bool) {
        hook::set_launcher_in_fullscreen(in_fullscreen);
        if self.launcher.in_fullscreen != in_fullscreen {
            let before = self.hook_now();
            self.launcher.in_fullscreen = in_fullscreen;
            self.update(before);
        }
    }

    /// `switcher.in_fullscreen` as [`keys_allowed`] decided: the hook stays over a fullscreen app, and sends its unassigned
    /// menu mask key there. It never keeps the launcher's Win machine active over one (`launcher.in_fullscreen` does).
    pub fn set_in_fullscreen(&mut self, in_fullscreen: bool) {
        hook::set_keys_in_fullscreen(in_fullscreen);
        if self.gate.in_fullscreen != in_fullscreen {
            let before = self.hook_now();
            self.gate.in_fullscreen = in_fullscreen;
            self.update(before);
        }
    }

    /// Sticky Keys was switched on or off (the app's `WM_SETTINGCHANGE` with `SPI_SETSTICKYKEYS`): read it again and move
    /// the launcher's gate. The fact is otherwise read only where a setting or a fact changes, never per key.
    pub fn refresh_sticky(&mut self) {
        let before = self.hook_now();
        self.update(before);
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
        self.set_launcher(false);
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

    /// The launcher's facts as they are now.
    #[cfg(test)]
    pub fn launcher_gate(&self) -> LauncherGate {
        self.launcher
    }

    /// The keyboard hook is wanted installed now (the switcher or the launcher).
    #[cfg(test)]
    pub fn hook_is_wanted(&self) -> bool {
        self.hook_now()
    }

    /// The thread is wanted to run now (a thread that was asked to end may still exist: [`running`](Self::running)).
    #[cfg(test)]
    pub fn thread_is_wanted(&self) -> bool {
        thread_wanted(&self.gate, &self.launcher)
    }

    /// The keyboard hook is wanted installed now: the switcher wants it, or the launcher is active.
    fn hook_now(&self) -> bool {
        hook_wanted(&self.gate, &self.launcher)
    }

    /// `before`: [`hook_now`](Self::hook_now) before the change that called this.
    fn update(&mut self, before: bool) {
        self.reap();
        // Where the launcher's `active` is recomputed, and only here: Sticky Keys is not read per key.
        self.launcher.sticky = self.launcher.on && (self.sticky)();
        if self.opts.hook {
            // Before the thread starts or the hook installs, so the procedure never runs on a stale fact.
            let flags = active_flags(&self.gate, &self.launcher);
            hook::set_switcher_active(flags.switcher);
            hook::set_launcher_active(flags.launcher);
        }
        if let Some(act) = self.life.sync(thread_wanted(&self.gate, &self.launcher)) {
            self.perform(act);
        }
        let hook = self.hook_now();
        if let Some(h) = &self.handle {
            h.set_hook(hook);
        }
        if hook != before {
            log::info!(
                "keyboard hook: {}",
                describe_hook(&self.gate, &self.launcher)
            );
        }
    }

    fn perform(&mut self, act: Act) {
        match act {
            Act::Spawn { gen } => match hook::spawn(gen, self.opts.clone(), self.hook_now()) {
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
        let ended = self
            .life
            .on_ended(gen, thread_wanted(&self.gate, &self.launcher));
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

/// What the one keyboard hook is, in words of the log: [`describe`] when the launcher is not in it.
fn describe_hook(gate: &Gate, launcher: &LauncherGate) -> &'static str {
    match (gate.hook(), launcher.active()) {
        (false, true) => "installed (launcher only)",
        (true, true) => "installed (switcher and launcher)",
        _ => describe(gate),
    }
}

#[cfg(test)]
mod tests;
