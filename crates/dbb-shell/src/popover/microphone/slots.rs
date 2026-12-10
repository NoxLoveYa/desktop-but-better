//! The slots of the window's content model: each quad, image and text of the popover has a fixed number, so a row that
//! goes away leaves a slot to clear and a row that comes uses a free one.

use dbb_win::glyph::Glyph;

/// The most rows the list under the current input can have (the failure row, the note, six inputs, "More", "Hidden (n)"
/// and the hidden inputs shown).
pub const MAX_LIST: usize = 20;
/// The most "In use" rows shown; the rest are not listed (the tip names them all).
pub const MAX_USERS: usize = 6;
/// The most separators: under the master row, under the list, over the links.
pub const MAX_SEPARATORS: usize = 3;

pub const QUAD_PLATE: usize = 0;
pub const QUAD_TRACK: usize = 1;
pub const QUAD_FILL: usize = 2;
pub const QUAD_THUMB: usize = 3;
pub const QUAD_MUTE: usize = 4;
pub const QUAD_SEP: usize = 5; // MAX_SEPARATORS slots
pub const QUAD_CHEVRON: usize = 8;
pub const QUAD_CURRENT: usize = 9;
pub const QUAD_LIST_GLYPH: usize = 20; // MAX_LIST slots
pub const QUAD_LIST_BTN: usize = 40; // MAX_LIST slots
pub const QUAD_USER_ICON: usize = 60; // MAX_USERS slots
pub const QUAD_USER_BTN: usize = 70; // MAX_USERS slots

pub const IMAGE_MUTE: usize = 0;
/// The images of the fixed glyphs of [`GLYPHS`] follow.
pub const IMAGE_GLYPH: usize = 1;
pub const IMAGE_USER: usize = 20; // MAX_USERS slots

pub const TEXT_PERCENT: usize = 0;
pub const TEXT_HEADER: usize = 1;
pub const TEXT_SOUND: usize = 2;
pub const TEXT_PRIVACY: usize = 3;
pub const TEXT_CURRENT: usize = 4;
pub const TEXT_CURRENT_DIM: usize = 5;
pub const TEXT_EMPTY: usize = 6;
pub const TEXT_LIST: usize = 10; // two per row, MAX_LIST rows
pub const TEXT_USER_NAME: usize = 50; // MAX_USERS slots
pub const TEXT_USER_DIM: usize = 60; // MAX_USERS slots

/// The glyphs that have an image slot of their own (one size each, see `Microphone::glyph_side`).
pub const GLYPHS: [Glyph; 14] = [
    Glyph::Headset,
    Glyph::Mic,
    Glyph::Headphones,
    Glyph::SpeakerDevice,
    Glyph::Monitor,
    Glyph::Digital,
    Glyph::Virtual,
    Glyph::Remote,
    Glyph::Eye,
    Glyph::EyeSlash,
    Glyph::ChevronRight,
    Glyph::ChevronDown,
    Glyph::Ignore,
    Glyph::Restore,
];

/// The image slot of one of the [`GLYPHS`].
pub fn glyph_slot(g: Glyph) -> usize {
    IMAGE_GLYPH + GLYPHS.iter().position(|x| *x == g).unwrap_or(0)
}
