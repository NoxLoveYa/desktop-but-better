//! The frame hook of the popup host: motion for a content that asks for it (`Content::animating`, docs/start-launcher.md
//! 11.3 L9). Pure: the clock is a [`ClockControl`], the time is an argument.
//!
//! While the content animates the host holds a frame clock (`dbb_win::frame_clock`), whose ticks reach the popup as
//! `Event::Frame { now }`. The content advances its animation on **every** tick (time-based, so its duration does not
//! depend on the limit); the pacer says on which ticks the popup also draws, by the `motion.fps_ratio` of the monitor it
//! is on ([`FrameLimit`], the rule the dock and the bars use). The tick that ends the run always draws, and the clock
//! parks with it, so a popup at rest wakes for nothing. A redraw the content asked for on a tick that did not draw is
//! owed to the next one that does.

use std::cell::RefCell;

use dbb_config::{effective_ratio, FpsRatio};
use windows::Win32::{Foundation::LPARAM, UI::WindowsAndMessaging::WM_APP};

use crate::anim::{ClockControl, FrameLimit};

/// The message the popup's frame clock posts to the popup's first input window (the input windows' own class: no other
/// code sends them anything in this range).
pub(super) const WM_FRAME: u32 = WM_APP + 0x50;

thread_local! {
    /// `motion.fps_ratio` as the app last told the popups (`popup::set_fps_ratio`), read when a motion starts. Default:
    /// half the refresh rate.
    pub(super) static RATIO: RefCell<FpsRatio> = RefCell::new(FpsRatio::default());
}

/// The `now` of an `Event::Frame` the host sends when it cannot make a frame clock: "finish now", the content jumps to the
/// end of its motion (`Content::animating`).
pub(super) const FINISH_NOW: i64 = i64::MAX;

/// A content that animates (`animating`) while the popup has no clock (`has_clock`) would stay on its first frame, so the
/// host sends it [`FINISH_NOW`].
pub(super) fn finishes_now(animating: bool, has_clock: bool) -> bool {
    animating && !has_clock
}

/// [`rate_of`] for the ratio the app set.
pub(super) fn current_rate(device: Option<&str>, hz: u32) -> (f32, u32) {
    RATIO.with_borrow(|r| rate_of(r, device, hz))
}

/// The limit a monitor `device` gets: `ratio` for it (`motion.fps_ratio`) on its refresh rate `hz`, as
/// `dbb_config::effective_ratio` makes it, and the rate itself (0: no limit, the monitor is not known).
pub(super) fn rate_of(ratio: &FpsRatio, device: Option<&str>, hz: u32) -> (f32, u32) {
    let share = device.map_or(ratio.default, |d| ratio.get(d));
    (effective_ratio(share, hz), hz)
}

/// The clock of one popup and the pacing of its frames.
pub(super) struct Pacer<C: ClockControl> {
    clock: C,
    /// The popup holds the clock: a run is on.
    held: bool,
    limit: FrameLimit,
    /// The content asked for a redraw on a tick that did not draw.
    owed: bool,
}

impl<C: ClockControl> Pacer<C> {
    pub(super) fn new(clock: C) -> Self {
        Self {
            clock,
            held: false,
            limit: FrameLimit::default(),
            owed: false,
        }
    }

    /// The content says whether it animates (`Content::animating`): the clock is taken when a run starts, given back
    /// when it ends (also when the content stopped without a tick of its own, a key that ends the motion), and left
    /// alone otherwise. `rate` is asked only when a run starts: the limit of the monitor, from [`rate_of`], and the
    /// pacing starts over from it. The rate is read once per run on purpose (the dock reads it on every tick): a popup
    /// motion is short, and a run that changes pace halfway would stutter more than it saves.
    ///
    /// Returns `true` when the run ended with a redraw still owed (the content asked for one on a tick that did not draw
    /// and no tick came after it): the caller draws it now.
    pub(super) fn follow(&mut self, animating: bool, rate: impl FnOnce() -> (f32, u32)) -> bool {
        match (animating, self.held) {
            (true, false) => {
                let (ratio, hz) = rate();
                self.limit = FrameLimit::default();
                self.limit.set(ratio, hz);
                self.owed = false;
                self.held = true;
                self.clock.acquire();
                false
            }
            (false, true) => {
                self.held = false;
                let owed = std::mem::take(&mut self.owed);
                self.clock.release();
                owed
            }
            _ => false,
        }
    }

    /// A frame message came in: `false` for a frame older than the latest posted, which is skipped (see
    /// `FrameClock::ack`). Called first thing, so the next frame may be posted while this one is handled.
    pub(super) fn ack(&self, lparam: LPARAM) -> bool {
        self.clock.ack(lparam)
    }

    /// The content has handled the tick at `now` (QPC, 100 ns; `period`: the measured frame period). `running`: it
    /// animates still (`Content::animating` after the event); `wants`: its reply asked for a redraw. Returns whether the
    /// popup draws now. The tick that ends the run draws whatever the limit says and gives the clock back.
    pub(super) fn settle(&mut self, now: i64, period: i64, running: bool, wants: bool) -> bool {
        let due = self.limit.should_draw(now, period, running);
        let want = wants || self.owed;
        self.owed = want && !due;
        if !running {
            // The last tick drew (`should_draw`), so nothing is owed here.
            self.follow(false, || (1.0, 0));
        }
        due && want
    }

    /// A run is on: the clock is held.
    pub(super) fn is_held(&self) -> bool {
        self.held
    }
}

#[cfg(test)]
mod tests;
