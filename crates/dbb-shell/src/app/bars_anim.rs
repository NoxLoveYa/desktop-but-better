//! The bars' motion over a fullscreen app in the app (docs/shell-design.md 4.4, "The bars' motion", and
//! `fullscreen::presence` for the rule): a summon brings the top bar and the dock up with a slide and a fade, and the end
//! of a summon takes them away with the reverse, before they drop out of topmost.
//!
//! The judging (`App::judge_fullscreen_with`) says which monitor's bars come or go with a summon ([`BarsAnim::note`]);
//! the z-order pass (`App::apply_z_order`) settles each bar with it ([`BarsAnim::settle`]): the topmost it asks for, and
//! the start of a run. The frames come from the top bars' clock, whose message the top bars' handler and this one share
//! (`App::on_bars_frame`); the clock is held exactly while a run is on, so nothing wakes at rest.

use std::collections::HashMap;

use dbb_win::frame_clock::Frame;
use windows::Win32::Foundation::{LPARAM, WPARAM};

use super::App;
use crate::bar::window::{BarWindow, Kind};
use crate::fullscreen::presence::{shift, Outcome};
use crate::fullscreen::{Move, Presence};
use crate::top_bar::TrayClock;

/// The motion of every bar that has had a summon, and what the last judging decided.
#[derive(Default)]
pub(super) struct BarsAnim {
    /// The summon's move of each monitor (by device) since the last z-order pass.
    moves: HashMap<String, Move>,
    /// By the bar's window.
    bars: HashMap<isize, Presence<TrayClock>>,
    /// "Animation effects", from `sync_animations`, and `motion.speed`: for the bars made from now on.
    on: bool,
    speed: f32,
}

impl BarsAnim {
    /// The judging decided that the bars of `device` come or go with a summon.
    pub(super) fn note(&mut self, moves: Vec<(String, Move)>) {
        self.moves.extend(moves);
    }

    pub(super) fn has_moves(&self) -> bool {
        !self.moves.is_empty()
    }

    /// The bar is on its way out: it counts as on top (refraction does not pause under it).
    pub(super) fn holds(&self, bar: isize) -> bool {
        self.bars.get(&bar).is_some_and(Presence::is_going)
    }

    /// Puts `bar` where the rule says (`up`: topmost) with the move of its monitor, if any: the topmost it gets (a run
    /// that goes out keeps it) and the shift and fade it starts with. `slides_in`: a summon-in is a run of ours (a dock
    /// that has its own reveal uses that). `clock`: the top bars' frame clock, `None` for no motion.
    pub(super) fn settle(
        &mut self,
        bar: &mut BarWindow,
        up: bool,
        slides_in: bool,
        clock: Option<&TrayClock>,
    ) {
        let mv = self.moves.get(&bar.device).copied();
        let (on, speed) = (self.on, self.speed);
        let presence = match (self.bars.contains_key(&bar.hwnd()), clock) {
            (true, _) => self.bars.get_mut(&bar.hwnd()),
            (false, Some(clock)) if mv.is_some() => Some(
                self.bars
                    .entry(bar.hwnd())
                    .or_insert_with(|| Presence::new(clock.clone(), on, speed)),
            ),
            _ => None,
        };
        let Some(p) = presence else {
            bar.set_topmost(up);
            return;
        };
        let topmost = p.settle(up, mv, slides_in);
        // Out of sight before it goes on top: a bar that comes never shows at full for a frame.
        show(bar, p.value());
        bar.set_topmost(topmost);
    }

    /// The z-order pass is done: the moves are taken, and a bar that is gone is forgotten (its run gives the clock back).
    pub(super) fn end_pass(&mut self, live: impl Iterator<Item = isize>) {
        self.moves.clear();
        let live: Vec<isize> = live.collect();
        self.bars.retain(|h, _| live.contains(h));
    }
}

/// `bar` shows `value` of itself: 1 as it always is, 0 out of sight (shifted away by its own height, faded out).
fn show(bar: &mut BarWindow, value: f32) {
    let down = bar.kind() == Kind::Dock;
    let glass = bar.glass();
    let travel = glass.rect().height() as f32;
    glass.set_presence(shift(value, travel, down), value.clamp(0.0, 1.0));
}

/// A run ended (or was ended by "Animation effects" going off): the bar is at rest. One that went out drops out of
/// topmost first, then shows as it always does, behind the game. Returns whether it dropped.
fn arrive(bar: &mut BarWindow, mv: Move) -> bool {
    let out = mv == Move::Out;
    if out {
        bar.set_topmost(false);
    }
    show(bar, 1.0);
    out
}

impl App {
    /// The judging decided which bars come or go with a summon.
    pub(super) fn note_bar_moves(&mut self, moves: Vec<(String, Move)>) {
        self.bars_anim.note(moves);
    }

    /// One frame of the top bars' clock for the bars' runs (the top bars' own handler has the message too and
    /// acknowledged it): the runs advance and the bars that the frame limit allows draw.
    pub(super) fn on_bars_frame(&mut self, wp: usize, lp: isize) {
        if !self.bars_anim.bars.values().any(Presence::is_running) {
            return;
        }
        // A frame that is not the latest posted: the newer one draws.
        if self
            .bars_anim
            .bars
            .values()
            .next()
            .is_some_and(|p| !p.ack(LPARAM(lp)))
        {
            return;
        }
        let frame = Frame::from_message(WPARAM(wp), LPARAM(lp));
        let mut dropped = false;
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            let Some(p) = self.bars_anim.bars.get_mut(&bar.hwnd()) else {
                continue;
            };
            let hz = self
                .monitors
                .iter()
                .find(|m| m.device == bar.device)
                .map_or(0, |m| m.refresh_hz);
            let ratio = self.settings.motion.fps_ratio.get(&bar.device);
            p.set_limit(dbb_config::effective_ratio(ratio, hz), hz);
            match p.on_frame(frame.target, frame.period) {
                Outcome::Idle | Outcome::Skip => {}
                Outcome::Draw => show(bar, p.value()),
                Outcome::Arrived(mv) => dropped |= arrive(bar, mv),
            }
        }
        if dropped {
            self.sync_refraction();
        }
    }

    /// "Animation effects" and `motion.speed` (`sync_animations`): the runs that are on end where they were going when
    /// motion goes off, and without a frame clock there is none.
    pub(super) fn sync_bars_motion(&mut self, on: bool) {
        let speed = self.settings.motion.speed;
        let on = on && self.top.frame_clock().is_some();
        self.bars_anim.on = on;
        self.bars_anim.speed = speed;
        let mut ended = Vec::new();
        for (&h, p) in self.bars_anim.bars.iter_mut() {
            p.set_speed(speed);
            if let Some(mv) = p.set_enabled(on) {
                ended.push((h, mv));
            }
        }
        let mut dropped = false;
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            if let Some(&(_, mv)) = ended.iter().find(|(h, _)| *h == bar.hwnd()) {
                dropped |= arrive(bar, mv);
            }
        }
        if dropped {
            self.sync_refraction();
        }
    }
}
