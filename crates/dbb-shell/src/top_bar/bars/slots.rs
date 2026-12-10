//! The slots of a top bar window's content model (`glass_window::content`) and the constants of what is drawn in them.

use dbb_win::text::Shadow;

// Slots in the window's content model (`glass_window::content`): text labels, image and quads each have their own.
pub(super) const TEXT_NAME: usize = 0;
pub(super) const TEXT_TITLE: usize = 1;
pub(super) const TEXT_CLOCK: usize = 2;
pub(super) const TEXT_BATTERY: usize = 3;
pub(super) const TEXT_MEDIA_TITLE: usize = 4;
pub(super) const TEXT_MEDIA_ARTIST: usize = 5;
/// The keyboard item's text, then the stats item's values (`MAX_STATS_TEXTS` of them, in order: the five kinds).
pub(super) const TEXT_KEYBOARD: usize = 6;
pub(super) const TEXT_STATS: usize = 7;
pub(super) const MAX_STATS_TEXTS: usize = 5;
/// Quad slots 0 to 7 are the plates, in [`ITEMS`] order.
pub(super) const QUAD_LOGO: usize = 8;
pub(super) const QUAD_BELL: usize = 9;
pub(super) const QUAD_LOGO_SHADOW: usize = 10;
pub(super) const QUAD_BELL_SHADOW: usize = 11;
pub(super) const QUAD_VOLUME: usize = 12;
pub(super) const QUAD_VOLUME_SHADOW: usize = 13;
pub(super) const QUAD_NETWORK: usize = 14;
pub(super) const QUAD_NETWORK_SHADOW: usize = 15;
pub(super) const QUAD_BATTERY: usize = 16;
pub(super) const QUAD_BATTERY_SHADOW: usize = 17;
pub(super) const QUAD_TRAY: usize = 18;
pub(super) const QUAD_TRAY_SHADOW: usize = 19;
/// The tray row's "more" item: its hover plate and its glyph.
pub(super) const QUAD_MORE_PLATE: usize = 20;
pub(super) const QUAD_MORE: usize = 21;
pub(super) const QUAD_MORE_SHADOW: usize = 22;
/// The hairline along the bottom of the full-width strip.
pub(super) const QUAD_STRIP_LINE: usize = 23;
/// The media item: the hover plates of its four parts (info, previous, play/pause, next), the cover (the picture, or the plate
/// of the app's icon or the note), the app's icon and the note, then the glyphs of the buttons, each with its shadow.
pub(super) const QUAD_MEDIA_PLATE: usize = 24;
pub(super) const QUAD_MEDIA_COVER: usize = 28;
pub(super) const QUAD_MEDIA_ICON: usize = 29;
pub(super) const QUAD_MEDIA_NOTE: usize = 30;
pub(super) const QUAD_MEDIA_NOTE_SHADOW: usize = 31;
pub(super) const QUAD_MEDIA_PREV: usize = 32;
pub(super) const QUAD_MEDIA_PREV_SHADOW: usize = 33;
pub(super) const QUAD_MEDIA_PLAY: usize = 34;
pub(super) const QUAD_MEDIA_PLAY_SHADOW: usize = 35;
pub(super) const QUAD_MEDIA_NEXT: usize = 36;
pub(super) const QUAD_MEDIA_NEXT_SHADOW: usize = 37;
/// The media item's volume slider: its hover plate, the track, the filled part and the knob; then the divider between the
/// item and the tray row.
pub(super) const QUAD_MEDIA_VOLUME_PLATE: usize = 38;
pub(super) const QUAD_MEDIA_VOLUME_TRACK: usize = 39;
pub(super) const QUAD_MEDIA_VOLUME_FILL: usize = 40;
pub(super) const QUAD_MEDIA_VOLUME_KNOB: usize = 41;
pub(super) const QUAD_MEDIA_DIVIDER: usize = 42;
/// The display item: its hover plate and its glyph with the shadow quad (its plate is not one of the first eight: [`ITEMS`]
/// is full).
pub(super) const QUAD_DISPLAY_PLATE: usize = 43;
pub(super) const QUAD_DISPLAY: usize = 44;
pub(super) const QUAD_DISPLAY_SHADOW: usize = 45;
/// The keyboard item's hover plate (its text is in a text slot), the Bluetooth item's plate, glyph and shadow, and the stats
/// item's plate. Not among the first eight: [`ITEMS`] is full.
pub(super) const QUAD_KEYBOARD_PLATE: usize = 46;
pub(super) const QUAD_BLUETOOTH_PLATE: usize = 47;
pub(super) const QUAD_BLUETOOTH: usize = 48;
pub(super) const QUAD_BLUETOOTH_SHADOW: usize = 49;
pub(super) const QUAD_STATS_PLATE: usize = 50;
/// The stats item's graph segments: graph `n` has bar `i` in quad `QUAD_SPARK + n * SPARK_BARS + i`.
pub(super) const QUAD_SPARK: usize = 51;
/// The most graph segments (CPU, memory and GPU; the temperature and the network stay text).
pub(super) const MAX_SPARKS: usize = 3;
/// The microphone item: its hover plate, its glyph with the shadow quad, and the in-use dot (a filled circle, no image).
/// After the stats item's graph segments (quads 51 to 80).
pub(super) const QUAD_MIC_PLATE: usize = 81;
pub(super) const QUAD_MIC: usize = 82;
pub(super) const QUAD_MIC_SHADOW: usize = 83;
pub(super) const QUAD_MIC_DOT: usize = 84;
/// The stats item's glyphs (`MAX_STAT_GLYPHS`): glyph `n` has its quad `QUAD_STATS_GLYPH + 2 * n` and the shadow quad after it
/// (image `IMAGE_STATS_GLYPH + n`); then the divider before the thermometer (a thin solid quad, no image).
pub(super) const QUAD_STATS_GLYPH: usize = 85;
pub(super) const QUAD_STATS_DIVIDER: usize = 93;
/// The tray icons drawn in the bar: icon `n` has the hover plate `QUAD_TRAY_PLATE + n` and the picture `QUAD_TRAY_ICON + n`
/// (image `IMAGE_TRAY_ICON + n`), `n < MAX_INLINE`.
pub(super) const QUAD_TRAY_PLATE: usize = 100;
pub(super) const QUAD_TRAY_ICON: usize = 200;
pub(super) const IMAGE_LOGO: usize = 0;
pub(super) const IMAGE_BELL: usize = 1;
pub(super) const IMAGE_VOLUME: usize = 2;
pub(super) const IMAGE_NETWORK: usize = 3;
pub(super) const IMAGE_BATTERY: usize = 4;
pub(super) const IMAGE_TRAY: usize = 5;
pub(super) const IMAGE_MORE: usize = 6;
/// The media item's pictures: the cover, the app's icon and the note, then the three buttons' glyphs.
pub(super) const IMAGE_MEDIA_COVER: usize = 7;
pub(super) const IMAGE_MEDIA_ICON: usize = 8;
pub(super) const IMAGE_MEDIA_NOTE: usize = 9;
pub(super) const IMAGE_MEDIA_PREV: usize = 10;
pub(super) const IMAGE_MEDIA_PLAY: usize = 11;
pub(super) const IMAGE_MEDIA_NEXT: usize = 12;
/// The display item's glyph.
pub(super) const IMAGE_DISPLAY: usize = 13;
/// The Bluetooth item's glyph.
pub(super) const IMAGE_BLUETOOTH: usize = 14;
/// The microphone item's glyph (the plain and the muted one share the slot).
pub(super) const IMAGE_MIC: usize = 15;
/// The stats item's glyphs: glyph `n` (`MAX_STAT_GLYPHS` of them) has image `IMAGE_STATS_GLYPH + n`.
pub(super) const IMAGE_STATS_GLYPH: usize = 16;
pub(super) const IMAGE_TRAY_ICON: usize = 100;
/// Plates under text and glyphs (content sits at 100 and up).
pub(super) const Z_PLATE: i32 = 100;
pub(super) const Z_CONTENT: i32 = 110;
/// The soft shadow of the text; the glyphs get the same shift as a hard copy.
pub(super) const TEXT_SHADOW: Shadow = Shadow {
    offset: [0, 1],
    blur: 2,
};
