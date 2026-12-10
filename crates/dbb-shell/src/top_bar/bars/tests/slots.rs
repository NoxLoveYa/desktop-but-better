//! No two items share a slot of the window's content model.

use super::*;
use crate::top_bar::compose::SPARK_BARS;

/// True when no number repeats.
fn all_distinct(mut slots: Vec<usize>) -> bool {
    let n = slots.len();
    slots.sort_unstable();
    slots.dedup();
    slots.len() == n
}

#[test]
fn every_quad_slot_is_used_by_one_thing_only() {
    let named = [
        QUAD_LOGO,
        QUAD_BELL,
        QUAD_LOGO_SHADOW,
        QUAD_BELL_SHADOW,
        QUAD_VOLUME,
        QUAD_VOLUME_SHADOW,
        QUAD_NETWORK,
        QUAD_NETWORK_SHADOW,
        QUAD_BATTERY,
        QUAD_BATTERY_SHADOW,
        QUAD_TRAY,
        QUAD_TRAY_SHADOW,
        QUAD_MORE_PLATE,
        QUAD_MORE,
        QUAD_MORE_SHADOW,
        QUAD_STRIP_LINE,
        QUAD_MEDIA_COVER,
        QUAD_MEDIA_ICON,
        QUAD_MEDIA_NOTE,
        QUAD_MEDIA_NOTE_SHADOW,
        QUAD_MEDIA_PREV,
        QUAD_MEDIA_PREV_SHADOW,
        QUAD_MEDIA_PLAY,
        QUAD_MEDIA_PLAY_SHADOW,
        QUAD_MEDIA_NEXT,
        QUAD_MEDIA_NEXT_SHADOW,
        QUAD_MEDIA_VOLUME_PLATE,
        QUAD_MEDIA_VOLUME_TRACK,
        QUAD_MEDIA_VOLUME_FILL,
        QUAD_MEDIA_VOLUME_KNOB,
        QUAD_MEDIA_DIVIDER,
        QUAD_DISPLAY_PLATE,
        QUAD_DISPLAY,
        QUAD_DISPLAY_SHADOW,
        QUAD_KEYBOARD_PLATE,
        QUAD_BLUETOOTH_PLATE,
        QUAD_BLUETOOTH,
        QUAD_BLUETOOTH_SHADOW,
        QUAD_STATS_PLATE,
        QUAD_MIC_PLATE,
        QUAD_MIC,
        QUAD_MIC_SHADOW,
        QUAD_MIC_DOT,
        QUAD_STATS_DIVIDER,
    ];
    let mut all: Vec<usize> = (0..ITEMS.len()).chain(named).collect();
    // The media item's four hover plates, the stats graph segments, and the tray icons' plates and pictures.
    all.extend(QUAD_MEDIA_PLATE..QUAD_MEDIA_PLATE + 4);
    all.extend(QUAD_SPARK..QUAD_SPARK + MAX_SPARKS * SPARK_BARS);
    // The stats glyphs, each a quad and its shadow quad.
    all.extend(QUAD_STATS_GLYPH..QUAD_STATS_GLYPH + 2 * MAX_STAT_GLYPHS);
    all.extend(QUAD_TRAY_PLATE..QUAD_TRAY_PLATE + MAX_INLINE);
    all.extend(QUAD_TRAY_ICON..QUAD_TRAY_ICON + MAX_INLINE);
    assert!(all_distinct(all), "two things draw in one quad slot");
}

#[test]
fn every_image_and_text_slot_is_used_by_one_thing_only() {
    let images = vec![
        IMAGE_LOGO,
        IMAGE_BELL,
        IMAGE_VOLUME,
        IMAGE_NETWORK,
        IMAGE_BATTERY,
        IMAGE_TRAY,
        IMAGE_MORE,
        IMAGE_MEDIA_COVER,
        IMAGE_MEDIA_ICON,
        IMAGE_MEDIA_NOTE,
        IMAGE_MEDIA_PREV,
        IMAGE_MEDIA_PLAY,
        IMAGE_MEDIA_NEXT,
        IMAGE_DISPLAY,
        IMAGE_BLUETOOTH,
        IMAGE_MIC,
    ];
    let mut all = images;
    all.extend(IMAGE_STATS_GLYPH..IMAGE_STATS_GLYPH + MAX_STAT_GLYPHS);
    all.extend(IMAGE_TRAY_ICON..IMAGE_TRAY_ICON + MAX_INLINE);
    assert!(all_distinct(all), "two things draw in one image slot");

    let mut texts = vec![
        TEXT_NAME,
        TEXT_TITLE,
        TEXT_CLOCK,
        TEXT_BATTERY,
        TEXT_MEDIA_TITLE,
        TEXT_MEDIA_ARTIST,
        TEXT_KEYBOARD,
    ];
    texts.extend(TEXT_STATS..TEXT_STATS + MAX_STATS_TEXTS);
    assert!(all_distinct(texts), "two things draw in one text slot");
}
