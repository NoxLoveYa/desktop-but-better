//! The radio's switch: what it shows between a press and the radio's answer (the wish), and the boxes of its track and
//! knob.
//!
//! A press shows the new state at once; the radio then follows through the worker's state, and the wish is dropped when
//! the radio agrees. A refused `set_radio` shows as `State::set_failed` growing (or as a request that was not taken): the
//! wish is dropped and the switch snaps back to the radio's own state.

use dbb_win::bluetooth::{RadioState, State};

use super::super::IRect;
use crate::bluetooth::radio_on;
use crate::menu::style::px;

/// The track's size at 100 % scale [U: taste].
pub(super) const TRACK_W: i32 = 34;
pub(super) const TRACK_H: i32 = 18;
/// The room between the track's edge and the knob.
const KNOB_INSET: i32 = 2;

/// The switch's state: the radio's, or what the user just asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Switch {
    /// What a press asked for, until the radio says so (or the system refuses).
    wish: Option<bool>,
    /// `State::set_failed` as last seen: a larger number is a refusal.
    failed_seen: u32,
}

impl Switch {
    pub(super) fn new(state: &State) -> Self {
        Self {
            wish: None,
            failed_seen: state.set_failed,
        }
    }

    /// On or off as drawn.
    pub(super) fn shown(&self, state: &State) -> bool {
        self.wish.unwrap_or_else(|| radio_on(state))
    }

    /// A press: the opposite of what is shown now. Returns what to ask the radio for.
    pub(super) fn press(&mut self, state: &State) -> bool {
        let want = !self.shown(state);
        self.wish = Some(want);
        want
    }

    /// The request was not taken (the worker does not run): back to the radio's state.
    pub(super) fn undo(&mut self) {
        self.wish = None;
    }

    /// Takes a new state. Returns `true` when what is drawn may have changed.
    pub(super) fn sync(&mut self, state: &State) -> bool {
        let before = self.wish;
        if state.set_failed != self.failed_seen {
            self.failed_seen = state.set_failed;
            self.wish = None;
        } else if let Some(want) = self.wish {
            let settled =
                matches!(state.radio, RadioState::On | RadioState::Off) && radio_on(state) == want;
            let lost = matches!(state.radio, RadioState::Disabled | RadioState::Unknown);
            if settled || lost {
                self.wish = None;
            }
        }
        before != self.wish
    }
}

/// The track's box centred on the height of `row`, with its right edge at `right`.
pub(super) fn track_in(row: IRect, right: i32, dpi: u32) -> IRect {
    let (w, h) = (px(TRACK_W, dpi), px(TRACK_H, dpi));
    IRect {
        x: right - w,
        y: row.y + (row.h - h) / 2,
        w,
        h,
    }
}

/// The knob inside `track`: a circle at the right end when on, at the left end when off.
pub(super) fn knob_in(track: IRect, on: bool, dpi: u32) -> IRect {
    let inset = px(KNOB_INSET, dpi);
    let d = (track.h - 2 * inset).max(1);
    IRect {
        x: if on {
            track.x + track.w - inset - d
        } else {
            track.x + inset
        },
        y: track.y + inset,
        w: d,
        h: d,
    }
}
