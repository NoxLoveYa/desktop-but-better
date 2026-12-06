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
    /// Tells the other programs to add their icons again.
    fn broadcast(&mut self);
    /// Answers messages until the host is asked to end.
    fn pump(&mut self);
    /// Destroys the window and what lives with it.
    fn destroy(&mut self);
}

/// Create, announce, raise, broadcast, pump; then, however the pump ended (also a panic that unwinds), destroy and broadcast
/// again: apps go back to explorer. The second broadcast is after the window is gone, or they would add their icons to us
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
            self.0.destroy();
            self.0.broadcast();
        }
    }
    let guard = Restore(steps);
    guard.0.ready();
    guard.0.raise();
    guard.0.broadcast();
    guard.0.pump();
    Ok(())
}

/// Whether the window must be raised: apps would reach another `Shell_TrayWnd` first (`first`: what `FindWindow` returns,
/// 0 when none).
pub fn needs_raise(first: isize, ours: isize) -> bool {
    first != 0 && first != ours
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

/// How often the host tells the other programs `TaskbarCreated` after an explorer restart: a program that answers every
/// `TaskbarCreated` with one of its own cannot make the host answer in turn without end.
#[derive(Default)]
pub struct RebroadcastGate {
    last: Option<u64>,
}

impl RebroadcastGate {
    pub const MIN_GAP_MS: u64 = 5000;

    /// `now` in milliseconds. `true` (and remembered) when a broadcast may be made.
    pub fn allow(&mut self, now: u64) -> bool {
        if self
            .last
            .is_some_and(|l| now.saturating_sub(l) < Self::MIN_GAP_MS)
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

/// A window of process `pid` is told `TaskbarCreated` unless it is one of `skip`'s.
pub fn broadcast_target(pid: u32, skip: &[u32]) -> bool {
    !skip.contains(&pid)
}
