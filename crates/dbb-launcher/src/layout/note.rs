//! The one-line note of a command mode (`docs/launcher-extras.md` §3.6): its place in the list and its rectangle.

use super::{scale, Block, Geometry, Item, RectI, HEADER_H};
use crate::view::Note;

/// Note line height, design px (a section header's).
pub const NOTE_H: i32 = HEADER_H;

/// Where the note sits against the rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// The first block of the list (the mode's help, a state or a failure).
    Above,
    /// After the rows and the hint (the prefix list of the empty state, the `kill` word).
    Below,
}

pub(super) fn place_of(note: Option<&Note>) -> Option<Place> {
    note.map(|n| match n {
        Note::Prefixes | Note::KillWord => Place::Below,
        _ => Place::Above,
    })
}

/// The note's block. Above, it goes with the first row; below, it is the last block (scrolled away with the rows
/// before it, like the hint line).
pub(super) fn item(place: Place, rows: usize, dpi: u32) -> Item {
    Item {
        block: Block::Note,
        height: scale(NOTE_H, dpi),
        owner: match place {
            Place::Above => 0,
            Place::Below => rows,
        },
    }
}

impl Geometry {
    /// The note line's rectangle.
    pub fn note_rect(&self) -> Option<RectI> {
        self.note
    }
}
