use super::*;

use dbb_config::ItemBackground;

use crate::glass_window::{Look, Paint};
use crate::top_bar::bars::plates::ink_of;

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

#[test]
fn an_element_with_its_own_plate_takes_the_glass_scheme_and_the_others_keep_the_wallpaper() {
    // Light glass (scheme 1) over a dark wallpaper (light ink): the wallpaper asks for light text, the glass for dark.
    let glass = Look {
        scheme: 1.0,
        opacity: 0.7,
        ..Look::default()
    };
    let wallpaper = Some(Ink::Light);
    let none = ItemBackground::default();
    let clock = ItemBackground {
        clock: true,
        ..none
    };
    let at = |item, look: &Look, full, b: &ItemBackground, pct| {
        ink_of(item, look, wallpaper, full, b, pct)
    };
    for item in ITEMS {
        assert_eq!(
            at(item, &glass, false, &none, 70),
            Ink::Light,
            "{item:?}: no glass, the wallpaper decides"
        );
        assert_eq!(
            at(item, &glass, true, &none, 70),
            Ink::Dark,
            "{item:?}: the whole strip decides for everything"
        );
    }
    for item in ITEMS {
        let want = if item == Item::Clock {
            Ink::Dark
        } else {
            Ink::Light
        };
        assert_eq!(
            at(item, &glass, false, &clock, 70),
            want,
            "{item:?}: only the plated element follows the glass"
        );
    }
    // Every toggle maps to its own element.
    let b = ItemBackground {
        windows: true,
        app: true,
        tray: true,
        volume: true,
        network: true,
        battery: true,
        bell: true,
        clock: false,
        ..ItemBackground::default()
    };
    for item in ITEMS {
        let want = if item == Item::Clock {
            Ink::Light
        } else {
            Ink::Dark
        };
        assert_eq!(at(item, &glass, false, &b, 70), want, "{item:?}");
    }
    // The same rule as the strip's: a faint glass leaves the text to the wallpaper, 0 % has no plate at all, the tint
    // (transparency off) is opaque, and high contrast follows its window colour.
    let faint = Look {
        opacity: 0.2,
        ..glass
    };
    assert_eq!(at(Item::Clock, &faint, false, &clock, 20), Ink::Light);
    assert_eq!(at(Item::Clock, &glass, false, &clock, 0), Ink::Light);
    assert_eq!(
        at(
            Item::Clock,
            &Look {
                opacity: 0.1,
                paint: Paint::Tint,
                ..glass
            },
            false,
            &clock,
            10
        ),
        Ink::Dark
    );
    let hc = Look {
        paint: Paint::HighContrast([1.0; 3]),
        scheme: 0.0,
        ..glass
    };
    assert_eq!(at(Item::Clock, &hc, false, &none, 70), Ink::Dark);
}
