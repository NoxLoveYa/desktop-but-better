//! Slots of the media popover window's content model (the pin button's are 900 and up) and the sizes of its glyphs, text and
//! stand-in images at 100 % scale.

use super::layout::MAX_ROWS;

pub(super) const Q_PLATE: usize = 0;
pub(super) const Q_TRACK: usize = 1;
pub(super) const Q_FILL: usize = 2;
pub(super) const Q_KNOB: usize = 3;
pub(super) const Q_COVER_BG: usize = 4;
pub(super) const Q_COVER: usize = 5;
pub(super) const Q_HEADER_ICON: usize = 6;
pub(super) const Q_PREVIOUS: usize = 7;
pub(super) const Q_PLAY: usize = 8;
pub(super) const Q_NEXT: usize = 9;
pub(super) const Q_SHUFFLE: usize = 10; // and the dot under it
pub(super) const Q_REPEAT: usize = 12; // and the dot under it
pub(super) const Q_SEPARATOR: usize = 14; // and the next
pub(super) const Q_ROW_BG: usize = 16; // MAX_ROWS slots each
pub(super) const Q_ROW_ART: usize = Q_ROW_BG + MAX_ROWS;
pub(super) const Q_ROW_PLAY: usize = Q_ROW_ART + MAX_ROWS;
pub(super) const Q_REST: usize = Q_ROW_PLAY + MAX_ROWS; // the play button's plate at rest
pub(super) const Q_MUTE: usize = Q_REST + 1;
pub(super) const Q_VTRACK: usize = Q_MUTE + 1;
pub(super) const Q_VFILL: usize = Q_VTRACK + 1;
pub(super) const Q_VTHUMB: usize = Q_VFILL + 1;

pub(super) const I_COVER: usize = 0;
pub(super) const I_HEADER: usize = 1;
pub(super) const I_PREVIOUS: usize = 2;
pub(super) const I_PLAY: usize = 3;
pub(super) const I_PAUSE: usize = 4;
pub(super) const I_NEXT: usize = 5;
pub(super) const I_SHUFFLE: usize = 6;
pub(super) const I_REPEAT: usize = 7;
pub(super) const I_REPEAT_ONE: usize = 8;
pub(super) const I_ROW_PLAY: usize = 9;
pub(super) const I_ROW_PAUSE: usize = 10;
pub(super) const I_ROW_ART: usize = 11; // MAX_ROWS slots
pub(super) const I_MUTE: usize = I_ROW_ART + MAX_ROWS;

pub(super) const T_NAME: usize = 0;
pub(super) const T_TITLE: usize = 1;
pub(super) const T_ARTIST: usize = 2;
pub(super) const T_ALBUM: usize = 3;
pub(super) const T_ELAPSED: usize = 4;
pub(super) const T_REMAINING: usize = 5;
pub(super) const T_OTHERS: usize = 6;
pub(super) const T_OPEN: usize = 7;
pub(super) const T_ROW_TITLE: usize = 8; // MAX_ROWS slots each
pub(super) const T_ROW_SUB: usize = T_ROW_TITLE + MAX_ROWS;
pub(super) const T_LEVEL: usize = T_ROW_SUB + MAX_ROWS;

/// Sizes at 100 % scale: glyphs, text, and the app icon and the note that stand in for a cover.
pub(super) const GLYPH_PLAY: i32 = 24;
pub(super) const GLYPH_MUTE: i32 = 16;
pub(super) const GLYPH_SKIP: i32 = 18;
pub(super) const GLYPH_MODE: i32 = 16;
pub(super) const GLYPH_ROW: i32 = 14;
pub(super) const ICON_BIG: i32 = 64;
pub(super) const NOTE_BIG: i32 = 48;
pub(super) const ICON_ROW: i32 = 24;
pub(super) const NOTE_ROW: i32 = 16;
pub(super) const ICON_HEADER: i32 = 16;
pub(super) const TITLE_PX: u32 = 15;
pub(super) const ARTIST_PX: u32 = 13;
pub(super) const ALBUM_PX: u32 = 12;
pub(super) const TIME_PX: u32 = 11;
pub(super) const LEVEL_PX: u32 = 11;
pub(super) const OTHERS_HEADER: &str = "Other players";
