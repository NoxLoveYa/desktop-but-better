use super::*;

#[test]
fn the_tray_slots_are_clear_of_the_fixed_ones_and_of_each_other() {
    let fixed_quads = [
        QUAD_LOGO,
        QUAD_BELL,
        QUAD_LOGO_SHADOW,
        QUAD_BELL_SHADOW,
        QUAD_VOLUME,
        QUAD_NETWORK,
        QUAD_BATTERY,
        QUAD_TRAY,
        QUAD_TRAY_SHADOW,
        QUAD_MORE_PLATE,
        QUAD_MORE,
        QUAD_MORE_SHADOW,
        QUAD_STRIP_LINE,
    ];
    let ranges = [
        (QUAD_TRAY_PLATE, QUAD_TRAY_PLATE + MAX_INLINE),
        (QUAD_TRAY_ICON, QUAD_TRAY_ICON + MAX_INLINE),
    ];
    for s in fixed_quads {
        assert!(ranges.iter().all(|(a, b)| s < *a || s >= *b), "quad {s}");
    }
    assert!(
        ranges[0].1 <= ranges[1].0,
        "the plates and the pictures do not overlap"
    );
    const {
        assert!(
            IMAGE_MORE != IMAGE_TRAY && IMAGE_TRAY_ICON > IMAGE_MORE,
            "the images of the icons come after the fixed ones"
        )
    };
    // The popover's pin button numbers its slots from 900: clear of ours too.
    const { assert!(QUAD_TRAY_ICON + MAX_INLINE < 900) };
}

#[test]
fn every_item_has_its_own_plate_and_the_slots_do_not_overlap() {
    // The plates take the quad slots 0.. in the order of ITEMS; the glyphs and their shadows come after them.
    let glyph_slots = [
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
        QUAD_STRIP_LINE,
    ];
    assert!(glyph_slots.iter().all(|s| *s >= ITEMS.len()));
    for (i, a) in glyph_slots.iter().enumerate() {
        assert!(glyph_slots[i + 1..].iter().all(|b| a != b));
    }
    assert!(
        ITEMS.contains(&Item::Volume)
            && ITEMS.contains(&Item::Network)
            && ITEMS.contains(&Item::Battery)
            && ITEMS.contains(&Item::Tray)
    );
    let images = [
        IMAGE_LOGO,
        IMAGE_BELL,
        IMAGE_VOLUME,
        IMAGE_NETWORK,
        IMAGE_BATTERY,
        IMAGE_TRAY,
    ];
    for (i, a) in images.iter().enumerate() {
        assert!(images[i + 1..].iter().all(|b| a != b));
    }
    let texts = [TEXT_NAME, TEXT_TITLE, TEXT_CLOCK, TEXT_BATTERY];
    for (i, a) in texts.iter().enumerate() {
        assert!(texts[i + 1..].iter().all(|b| a != b));
    }
}
