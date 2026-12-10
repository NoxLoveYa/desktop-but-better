//! The dock as a drop target (`docs/dock-extras.md` 2.2, 5.4). `dbb_win::ole` does the OLE side; this file is what the dock
//! adds to it:
//!
//! * **The zones**: where a drag is accepted. The dock's input window answers `Bin` over the Recycle Bin's slot (widened by
//!   half a gap on each side and as tall as the glass, so the aim need not be exact); an auto-hiding dock's trigger window
//!   answers `Reveal` over its whole band (the drag only brings the dock up). The zones are screen pixels of the dock *at
//!   rest*: a drag holds the mouse capture, so no hover or magnification moves the slots meanwhile, and the slide of a
//!   dock on its way up does not move them either (the final place is where the drag ends). Written at each layout,
//!   read by OLE inside a drag's message loop (`pure`, tested).
//! * **The queue**: the drop target's callback only posts. It pushes the event, tagged with the window it came from, on
//!   a thread-local queue and posts `WM_APP_DROP`; the handler drains the queue (`DockUi::on_drop`), as `popup` does.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use dbb_win::ole::{DropEvent, DropZones, Notify, ZoneKind};

use super::layout::Slots;
use crate::bar::Rect;
use crate::msgs::{self, dock_extras::WM_APP_DROP};

/// A drop event and the window whose drop target reported it (the dock's input window or a trigger window).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tagged {
    pub window: isize,
    pub event: DropEvent,
}

thread_local! {
    static QUEUE: RefCell<VecDeque<Tagged>> = const { RefCell::new(VecDeque::new()) };
}

/// The callback of the drop target of `window`: queues the event and wakes the app window. It never touches app state.
pub fn notify(window: isize) -> Notify {
    Rc::new(move |event| {
        QUEUE.with(|q| q.borrow_mut().push_back(Tagged { window, event }));
        msgs::post(WM_APP_DROP, 0, 0);
    })
}

/// The queued events, oldest first.
pub fn take() -> Vec<Tagged> {
    QUEUE.with(|q| q.borrow_mut().drain(..).collect())
}

/// An OLE rectangle (`x`, `y`, `w`, `h`) of a screen rectangle; `None` when it is empty.
fn ole_rect(r: Rect) -> Option<dbb_glass::Rect> {
    let (w, h) = (r.right.checked_sub(r.left)?, r.bottom.checked_sub(r.top)?);
    (w > 0 && h > 0).then_some(dbb_glass::Rect {
        x: r.left,
        y: r.top,
        w: w as u32,
        h: h as u32,
    })
}

/// The zone of the Recycle Bin: slot `bin` of the dock whose glass at rest is `glass` (screen pixels), `slots` the
/// positions at rest (from the glass's left edge), `gap` the space between slots. Half a gap wider on each side so the
/// zones of neighbours meet, and the glass's own height.
pub fn bin_zone(glass: Rect, slots: &Slots, gap: f32, bin: usize) -> Option<Rect> {
    let (left, width) = (*slots.left.get(bin)?, *slots.width.get(bin)?);
    let half = gap / 2.0;
    Some(Rect {
        left: glass.left + (left - half).floor() as i32,
        top: glass.top,
        right: glass.left + (left + width + half).ceil() as i32,
        bottom: glass.bottom,
    })
}

/// What the dock's input window answers: `Bin` over the Recycle Bin's slot, nothing elsewhere. `bin` is the slot's index
/// among `slots`, `None` when the dock has no bin.
pub fn input_zones(glass: Option<Rect>, slots: &Slots, gap: f32, bin: Option<usize>) -> DropZones {
    let zone = glass
        .zip(bin)
        .and_then(|(glass, bin)| bin_zone(glass, slots, gap, bin))
        .and_then(ole_rect);
    DropZones {
        zones: zone.map(|r| (r, ZoneKind::Bin)).into_iter().collect(),
    }
}

/// What an auto-hiding dock's trigger window answers: `Reveal` over its whole band (`bounds`: where the window is, `None`
/// while it is hidden). The drag only brings the dock up; nothing is dropped there.
pub fn trigger_zones(bounds: Option<Rect>) -> DropZones {
    DropZones {
        zones: bounds
            .and_then(ole_rect)
            .map(|r| (r, ZoneKind::Reveal))
            .into_iter()
            .collect(),
    }
}

#[cfg(test)]
mod tests;
