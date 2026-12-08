//! When the hook thread runs and when its hook is installed: pure, so the rules are tested without a thread.
//!
//! The thread runs while the switcher is wanted (the setting is on and the session is not locked) and is parked in
//! `GetMessageW` otherwise it uses nothing. The keyboard hook is installed on top of that only while no fullscreen app
//! is in front, unless the person asked for it there too (`docs/window-switching.md` 3.3 "When the hook is installed").

/// What decides the hook.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gate {
    /// `switcher.enabled` and the session is not locked.
    pub wanted: bool,
    /// A fullscreen app (a game) is in front.
    pub fullscreen: bool,
    /// `switcher.in_fullscreen`: keep the hook over a fullscreen app.
    pub in_fullscreen: bool,
}

impl Gate {
    /// The keyboard hook is wanted.
    pub fn hook(&self) -> bool {
        self.wanted && (self.in_fullscreen || !self.fullscreen)
    }
}

/// What decides whether the launcher's Win key machine is active (`docs/start-launcher.md` 2.4). Over a fullscreen app it
/// is active only with `launcher.in_fullscreen`; `switcher.in_fullscreen` keeps the hook over a game for the switcher
/// alone and never counts here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LauncherGate {
    /// `launcher.enabled`, `launcher.win_key`, and the session is not locked.
    pub on: bool,
    /// A fullscreen app (a game) is in front.
    pub fullscreen: bool,
    /// `launcher.in_fullscreen` (counts only with `launcher.win_key`): the Win machine stays active over a fullscreen app.
    pub in_fullscreen: bool,
    /// Sticky Keys is on: a latched Win tap would open the panel and break sticky Win shortcuts, so the launcher stays
    /// out and Windows decides.
    pub sticky: bool,
}

impl LauncherGate {
    /// The Win machine takes Win taps and Ctrl+Esc.
    pub fn active(&self) -> bool {
        self.on && (self.in_fullscreen || !self.fullscreen) && !self.sticky
    }
}

/// The thread runs while the switcher or the launcher is wanted (parked in `GetMessageW` otherwise it uses nothing).
pub fn thread_wanted(switcher: &Gate, launcher: &LauncherGate) -> bool {
    switcher.wanted || launcher.on
}

/// The one keyboard hook is installed while the switcher wants it or the launcher is active (`docs/start-launcher.md`
/// 2.8).
pub fn hook_wanted(switcher: &Gate, launcher: &LauncherGate) -> bool {
    switcher.hook() || launcher.active()
}

/// The two flags the keyboard procedure reads: which machines run in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Active {
    /// The switcher's machine runs (`SWITCHER_ACTIVE`): the switcher wants the hook.
    pub switcher: bool,
    /// The launcher's Win machine takes Win taps and Ctrl+Esc (`LAUNCHER_ACTIVE`).
    pub launcher: bool,
}

/// The flags the facts decide, written before the thread starts or the hook installs.
pub fn active_flags(switcher: &Gate, launcher: &LauncherGate) -> Active {
    Active {
        switcher: switcher.hook(),
        launcher: launcher.active(),
    }
}

/// What the owner of the handle must do about the thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Start generation `gen`.
    Spawn { gen: u64 },
    /// Ask the running thread to end (it uninstalls its hook on the way out).
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// No thread.
    Stopped,
    /// A thread runs (it may not have said it is ready yet).
    Running { ready: bool },
    /// A stop was asked for; the thread's `EV_ENDED` is not here yet.
    Ending,
}

/// What came of a thread's end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ended {
    /// A new thread to start now (the switcher was wanted again while the old one ended).
    pub act: Option<Act>,
    /// The thread ended although nobody asked it to (a panic, a queue that could not be made).
    pub unexpected: bool,
    /// The message was about an older thread: nothing changed.
    pub old: bool,
}

/// The state of at most one hook thread.
#[derive(Debug)]
pub struct Life {
    gen: u64,
    phase: Phase,
}

impl Life {
    pub fn new() -> Self {
        Self {
            gen: 0,
            phase: Phase::Stopped,
        }
    }

    /// The generation of the newest thread (0: none yet).
    pub fn gen(&self) -> u64 {
        self.gen
    }

    /// A thread exists (running, or ending but not gone).
    pub fn alive(&self) -> bool {
        self.phase != Phase::Stopped
    }

    /// The thread said its queue exists.
    #[cfg(test)]
    pub fn ready(&self) -> bool {
        matches!(self.phase, Phase::Running { ready: true })
    }

    /// The switcher is `wanted` (or no longer): the step that follows, if any. A thread that is still ending is waited
    /// for: its `EV_ENDED` ([`on_ended`](Self::on_ended)) starts the next one, so two threads never run at once.
    pub fn sync(&mut self, wanted: bool) -> Option<Act> {
        match (self.phase, wanted) {
            (Phase::Stopped, true) => Some(self.spawn()),
            (Phase::Running { .. }, false) => {
                self.phase = Phase::Ending;
                Some(Act::Quit)
            }
            _ => None,
        }
    }

    fn spawn(&mut self) -> Act {
        self.gen += 1;
        self.phase = Phase::Running { ready: false };
        Act::Spawn { gen: self.gen }
    }

    /// The thread could not be started at all.
    pub fn spawn_failed(&mut self) {
        self.phase = Phase::Stopped;
    }

    /// `EV_READY` of generation `gen`. `false` for an older thread's.
    pub fn on_ready(&mut self, gen: u64) -> bool {
        if gen != self.gen {
            return false;
        }
        if let Phase::Running { ready } = &mut self.phase {
            *ready = true;
        }
        true
    }

    /// `EV_ENDED` of generation `gen` (also found when the thread is finished and the message was lost), `wanted`: what
    /// the owner wants now. A thread that ended by itself is not started again here: that would loop on a hook that
    /// cannot be made; the next change of the wish starts it.
    pub fn on_ended(&mut self, gen: u64, wanted: bool) -> Ended {
        if gen != self.gen || self.phase == Phase::Stopped {
            return Ended {
                act: None,
                unexpected: false,
                old: true,
            };
        }
        let asked = self.phase == Phase::Ending;
        self.phase = Phase::Stopped;
        Ended {
            act: (asked && wanted).then(|| self.spawn()),
            unexpected: !asked,
            old: false,
        }
    }
}

impl Default for Life {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
