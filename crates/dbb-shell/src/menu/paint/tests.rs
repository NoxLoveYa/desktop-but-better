use super::*;

#[test]
fn rows_never_share_a_slot() {
    let mut quads = HashSet::from([0usize]);
    let mut texts = HashSet::new();
    for r in 0..40 {
        for part in [Part::Lead, Part::Chevron, Part::Line] {
            assert!(quads.insert(quad_slot(r, part)), "quad slot of row {r}");
        }
        assert!(
            texts.insert(text_slot(r, false)) && texts.insert(text_slot(r, true)),
            "text slot of row {r}"
        );
    }
}

#[test]
fn every_glyph_has_its_own_image_slot_below_the_chevron_slot() {
    let slots: HashSet<usize> = Glyph::ALL.iter().map(|g| glyph_slot(*g)).collect();
    assert_eq!(slots.len(), Glyph::ALL.len());
    assert!(slots.iter().all(|s| *s < CHEVRON_IMAGE));
}

#[test]
fn shifting_moves_a_box_into_window_pixels() {
    let r = shifted(
        IRect {
            x: 6,
            y: 34,
            w: 100,
            h: 28,
        },
        [12.0, 12.0],
    );
    assert_eq!((r.x, r.y, r.w, r.h), (18.0, 46.0, 100.0, 28.0));
}
