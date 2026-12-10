//! OLE drag and drop on the UI thread (`docs/dock-extras.md` 2.2, 4.5, 5.4).
//!
//! * [`register_drop`]: one drop target per window (the dock's input window, the auto-hiding dock's trigger window). It
//!   answers from a snapshot of [`DropZones`] and reports through a [`Notify`] callback that only posts.
//! * [`drag_paths`]: a shell drag of files of one folder, with the shell's own drag image.
//! * [`paths_of`] and [`has_files`]: what a data object holds.
//!
//! Threading: everything here runs on the UI thread, which has called `OleInitialize` (a single-threaded apartment).
//! OLE calls the drop target's methods on that thread, inside the message loop of a drag (ours or another program's).
//! A callback must not touch app state: it posts and returns. [`drag_paths`] blocks in OLE's loop until the drop and
//! runs the drop target's callbacks re-entrantly, so call it from a posted message's handler with no `RefCell` of the
//! app borrowed.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use dbb_glass::Rect;

mod data;
mod drag;
mod drop_target;

pub use data::{has_files, paths_of};
pub(crate) use drag::data_object_for;
pub use drag::drag_paths;
pub use drop_target::{register_drop, DropReg};

#[cfg(test)]
mod tests;

/// What a screen area of the dock does with a drag that passes over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneKind {
    /// The Recycle Bin item: files dropped here are moved to the bin.
    Bin,
    /// The trigger window of an auto-hiding dock: the drag only reveals the dock; no drop is accepted.
    Reveal,
}

/// What the dock answers while a drag passes over it. Read in the drop target's callbacks (UI thread, inside the drag's
/// message loop), so it is a snapshot the dock writes at each layout, never the app state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DropZones {
    /// The zones in screen pixels; the first one that holds the point wins.
    pub zones: Vec<(Rect, ZoneKind)>,
}

impl DropZones {
    /// The zone under a screen point, if any.
    pub fn at(&self, x: i32, y: i32) -> Option<ZoneKind> {
        self.zones
            .iter()
            .find(|(r, _)| contains(*r, x, y))
            .map(|&(_, kind)| kind)
    }
}

/// True when the point is inside the rect (right and bottom edges excluded).
fn contains(r: Rect, x: i32, y: i32) -> bool {
    let (x, y) = (i64::from(x), i64::from(y));
    let (left, top) = (i64::from(r.x), i64::from(r.y));
    x >= left && x < left + i64::from(r.w) && y >= top && y < top + i64::from(r.h)
}

/// The effect of a drag, the one the drop target answers and the one a finished drag reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropEffect {
    /// Nothing happens: the drag is refused or was cancelled.
    None,
    /// A copy.
    Copy,
    /// A move.
    Move,
    /// A shortcut.
    Link,
}

impl DropEffect {
    const COPY: u32 = 1;
    const MOVE: u32 = 2;
    const LINK: u32 = 4;

    /// The effect of an OLE `DROPEFFECT` value: move before copy before link when several bits are set.
    pub fn from_raw(raw: u32) -> Self {
        if raw & Self::MOVE != 0 {
            Self::Move
        } else if raw & Self::COPY != 0 {
            Self::Copy
        } else if raw & Self::LINK != 0 {
            Self::Link
        } else {
            Self::None
        }
    }

    /// The OLE `DROPEFFECT` value.
    pub fn raw(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Copy => Self::COPY,
            Self::Move => Self::MOVE,
            Self::Link => Self::LINK,
        }
    }

    /// The wanted effect when the source allows it, else `None`. No fallback: a move the source does not allow is not
    /// shown as a copy (the cursor would promise a copy that is a deletion).
    pub fn fit(self, allowed: u32) -> Self {
        let bit = match self {
            Self::None => return Self::None,
            Self::Copy => Self::COPY,
            Self::Move => Self::MOVE,
            Self::Link => Self::LINK,
        };
        if allowed & bit != 0 {
            self
        } else {
            Self::None
        }
    }
}

/// The zone under the drag point and the effect the dock answers there: a move over the bin when the data holds file
/// system items, nothing everywhere else (the trigger window only reveals the dock).
pub fn effect_for(
    zones: &DropZones,
    point: (i32, i32),
    has_files: bool,
) -> (Option<ZoneKind>, DropEffect) {
    let kind = zones.at(point.0, point.1);
    let effect = match kind {
        Some(ZoneKind::Bin) if has_files => DropEffect::Move,
        _ => DropEffect::None,
    };
    (kind, effect)
}

/// The zone a drop at `point` goes to, or `None` when it is refused: only a drop that is a move over a zone that wants
/// one (the files go to the bin) and that the source allows as a move counts. A copy-only source would keep its files
/// and we would recycle them, so it gets no drop.
pub fn drop_kind(
    zones: &DropZones,
    point: (i32, i32),
    has_paths: bool,
    allowed: u32,
) -> Option<ZoneKind> {
    match effect_for(zones, point, has_paths) {
        (Some(kind), wanted) if wanted.fit(allowed) == DropEffect::Move => Some(kind),
        _ => None,
    }
}

/// What the drop target reports. The app turns each into one posted message (the payload goes in a thread-local queue).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropEvent {
    /// A drag entered the window (any data: the auto-hiding dock reveals itself).
    Enter,
    /// The zone under the drag changed; `kind` is `None` outside every zone. Sent only on a change.
    Over {
        /// Screen x of the drag point.
        x: i32,
        /// Screen y of the drag point.
        y: i32,
        /// The zone under the point.
        kind: Option<ZoneKind>,
    },
    /// The drag left the window, was cancelled, or ended in a drop (sent after the `Drop`).
    Leave,
    /// Files were dropped on a zone that accepts them.
    Drop {
        /// The zone that took the drop.
        kind: ZoneKind,
        /// The file system paths of the dropped items.
        paths: Vec<PathBuf>,
    },
}

/// The callback of a drop target. It posts a message and returns; it never touches app state.
pub type Notify = Rc<dyn Fn(DropEvent)>;

/// The zones a drop target reads, shared with the dock that writes them.
pub type SharedZones = Rc<RefCell<DropZones>>;
