//! The sequence of a host's life (pure: tested with a fake), the raise limiter and the broadcast gate.

use std::collections::VecDeque;

/// What a host does, in the order [`run_steps`] calls them.
pub trait Steps {
    /// Makes the window (and what lives with it). Nothing exists when this fails.
    fn create(&mut self) -> Result<(), String>;
    /// A stop was asked for before the window was announced: the window is destroyed and nobody was told about it.
    fn cancelled(&self) -> bool {
        false
    }
    /// The window exists (the UI and the guard are told).
    fn ready(&mut self);
    /// Puts the window above explorer's in the z-order.
    fn raise(&mut self);
    /// Starts watching explorer's tray (the explorer observer, `observe`), so what the apps do in answer to the broadcast
    /// is seen wherever it lands. A failure is logged and the host runs without it.
    fn hook(&mut self);
    /// Tells the other programs to add their icons again.
    fn broadcast(&mut self);
    /// Answers messages until the host is asked to end.
    fn pump(&mut self);
    /// Stops watching explorer's tray: the hook is removed.
    fn unhook(&mut self);
    /// Destroys the window and what lives with it.
    fn destroy(&mut self);
}

/// Create, announce, raise, hook, broadcast, pump; then, however the pump ended (also a panic that unwinds), unhook, destroy
/// and broadcast again: apps go back to explorer. The hook is in before the first broadcast (the apps' re-adds are seen
/// wherever they land) and out before the window is destroyed and before the second broadcast. The second broadcast is after
/// the window is gone, or they would add their icons to us
/// again. A stop asked for right after the start ends before the apps were told anything, so it tells them nothing either.
pub fn run_steps(steps: &mut impl Steps) -> Result<(), String> {
    steps.create()?;
    if steps.cancelled() {
        steps.destroy();
        return Ok(());
    }
    struct Restore<'a, S: Steps>(&'a mut S);
    impl<S: Steps> Drop for Restore<'_, S> {
        fn drop(&mut self) {
            self.0.unhook();
            self.0.destroy();
            self.0.broadcast();
        }
    }
    let guard = Restore(steps);
    guard.0.ready();
    guard.0.raise();
    guard.0.hook();
    guard.0.broadcast();
    guard.0.pump();
    Ok(())
}

/// Whether the window must be raised: apps would reach another `Shell_TrayWnd` first (`first`: what `FindWindow` returns,
/// 0 when none).
pub fn needs_raise(first: isize, ours: isize) -> bool {
    first != 0 && first != ours
}

/// When a z-order event is checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckWhen {
    /// In the event's own call: the re-add window of a broadcast is open and an app may add its icon this very moment.
    Now,
    /// After the debounce (25 ms): a burst of events costs one check.
    Debounced,
}

/// `in_settle`: the re-add window of a broadcast is open ([`RebroadcastGate::in_settle`]).
pub fn check_when(in_settle: bool) -> CheckWhen {
    if in_settle {
        CheckWhen::Now
    } else {
        CheckWhen::Debounced
    }
}

/// The checks of the z-order after a broadcast, in milliseconds after it: apps re-add their icons in the first fraction of a
/// second, slow ones within about two. The last check ends the window and the host logs how many icons it holds.
pub const SETTLE_CHECKS_MS: [u32; 4] = [60, 400, 1000, 2000];

/// What one z-order check decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Ours is the first `Shell_TrayWnd` (or there is none): nothing to do.
    Fine,
    /// Another one is first: raise ours.
    Raise,
    /// Another one is first and the raises of the last moments were too many: leave it for now.
    Throttled,
}

/// The decision of a z-order check. `first`: what `FindWindow` returns, `ours`: our window, `in_settle`: the re-add window of
/// a broadcast is open ([`RebroadcastGate::in_settle`]).
///
/// Only a raise that is *needed* counts against the limiter: a check that finds our window first costs nothing (every
/// foreground change makes one, and a burst of them used up the whole budget, so the raise that mattered was refused). In
/// the re-add window nothing is limited: an app that adds its icon to explorer's window in that window is lost, so the host
/// raises as often as the checks come (one per debounce, a few per second at most).
pub fn raise_verdict(
    first: isize,
    ours: isize,
    in_settle: bool,
    limiter: &mut RaiseLimiter,
    now: u64,
) -> Verdict {
    if !needs_raise(first, ours) {
        Verdict::Fine
    } else if in_settle || limiter.allow(now) {
        Verdict::Raise
    } else {
        Verdict::Throttled
    }
}

/// At most [`RaiseLimiter::MAX`] raises in [`RaiseLimiter::WINDOW_MS`]: if explorer raises its window back every time (a
/// fight), the host stops raising for the rest of the window instead of spinning.
#[derive(Default)]
pub struct RaiseLimiter {
    times: VecDeque<u64>,
}

impl RaiseLimiter {
    pub const MAX: usize = 20;
    pub const WINDOW_MS: u64 = 2000;

    /// `now` in milliseconds. `true` and counted when one more raise is allowed.
    pub fn allow(&mut self, now: u64) -> bool {
        while self
            .times
            .front()
            .is_some_and(|t| now.saturating_sub(*t) >= Self::WINDOW_MS)
        {
            self.times.pop_front();
        }
        if self.times.len() >= Self::MAX {
            return false;
        }
        self.times.push_back(now);
        true
    }
}

/// The processes told `TaskbarCreated` about one adopted icon (see `forward::adopt_after_forward`): each at most once per
/// host start, so an app that answers by deleting and adding its icon is not told again and again. Bounded: a hostile sender
/// of adoptable calls cannot grow it, and past the bound nobody is told any more.
#[derive(Default)]
pub struct OncePerPid {
    told: Vec<u32>,
}

impl OncePerPid {
    pub const MAX: usize = 256;

    /// `true` (and remembered) the first time `pid` is asked about; `false` for a pid we cannot name (0), one asked before,
    /// and any pid once [`MAX`](Self::MAX) are remembered.
    pub fn first(&mut self, pid: u32) -> bool {
        if pid == 0 || self.told.len() >= Self::MAX || self.told.contains(&pid) {
            return false;
        }
        self.told.push(pid);
        true
    }
}

/// How often the host tells the other programs `TaskbarCreated`: a program that answers every `TaskbarCreated` with one of its
/// own cannot make the host answer in turn without end.
///
/// A **start** (the host's first broadcast, the one after an explorer restart) is [`allow`](Self::allow): at most one per
/// [`MIN_GAP_MS`](Self::MIN_GAP_MS). It opens the re-add window ([`SETTLE_MS`](Self::SETTLE_MS)) in which a **retry**
/// ([`retry`](Self::retry)) is allowed when explorer's taskbar got above ours (the apps that added their icons meanwhile went
/// to explorer): at most [`MAX_RETRIES`](Self::MAX_RETRIES) per start, each one opening the window again.
#[derive(Default)]
pub struct RebroadcastGate {
    last: Option<u64>,
    retries: u32,
}

impl RebroadcastGate {
    pub const MIN_GAP_MS: u64 = 5000;
    /// The window after a broadcast in which apps re-add their icons (longer than the last of [`SETTLE_CHECKS_MS`]).
    pub const SETTLE_MS: u64 = 2500;
    pub const MAX_RETRIES: u32 = 3;

    /// `now` in milliseconds. `true` (and remembered, retries counted from zero) when a broadcast may be made.
    pub fn allow(&mut self, now: u64) -> bool {
        if self
            .last
            .is_some_and(|l| now.saturating_sub(l) < Self::MIN_GAP_MS)
        {
            return false;
        }
        self.last = Some(now);
        self.retries = 0;
        true
    }

    /// The re-add window of the last broadcast is open at `now`.
    pub fn in_settle(&self, now: u64) -> bool {
        self.last
            .is_some_and(|l| now.saturating_sub(l) < Self::SETTLE_MS)
    }

    /// `true` (and remembered) when a broadcast may be made again because explorer's window got above ours inside the re-add
    /// window, and this start has not used its retries yet.
    pub fn retry(&mut self, now: u64) -> bool {
        if !self.in_settle(now) || self.retries >= Self::MAX_RETRIES {
            return false;
        }
        self.retries += 1;
        self.last = Some(now);
        true
    }

    /// Retries made since the last start.
    pub fn retries(&self) -> u32 {
        self.retries
    }
}

/// A window of process `pid` is told `TaskbarCreated` unless it is one of `skip`'s.
pub fn broadcast_target(pid: u32, skip: &[u32]) -> bool {
    !skip.contains(&pid)
}

/// The windows of explorer's taskbar (the primary one and the secondary ones). Not told `TaskbarCreated`: answering it, the
/// taskbar put itself above our window (explorer's other windows, which re-add the shell's own icons on it, are told).
pub fn taskbar_class(class: &str) -> bool {
    matches!(class, "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

/// Whether the window of process `pid` with class `class` is posted `TaskbarCreated`: not a taskbar window, not of a process
/// in `skip`, and, in a **retry** (`held`: the process owns an icon we hold), only a process that holds none: one that
/// already put its icon with us would delete and add it again for nothing, and an add made in that churn may land on
/// explorer's taskbar.
pub fn window_target(pid: u32, class: &str, skip: &[u32], held: bool) -> bool {
    !taskbar_class(class) && broadcast_target(pid, skip) && !held
}
