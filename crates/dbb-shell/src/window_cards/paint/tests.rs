use super::*;

#[test]
fn the_selection_is_plated_at_pressed_strength_and_the_hover_lighter() {
    let m = Marks {
        selected: Some(1),
        hover: Some(2),
        hover_close: false,
    };
    assert_eq!(m.plate(0), None);
    assert_eq!(m.plate(1), Some(true));
    assert_eq!(m.plate(2), Some(false));
}

#[test]
fn the_selection_wins_over_the_hover_on_the_same_card() {
    let m = Marks {
        selected: Some(3),
        hover: Some(3),
        hover_close: true,
    };
    assert_eq!(m.plate(3), Some(true));
}

#[test]
fn the_close_glyph_shows_on_the_selected_and_the_hovered_card_only() {
    let m = Marks {
        selected: Some(1),
        hover: Some(2),
        hover_close: false,
    };
    assert!(!m.shows_close(0));
    assert!(m.shows_close(1));
    assert!(m.shows_close(2));
    assert!(!Marks::default().shows_close(0));
}

#[test]
fn a_cards_slots_never_meet_another_cards() {
    let s = Slots {
        quad: 100,
        image: 200,
        text: 300,
    };
    let mut quads = Vec::new();
    let mut images = vec![s.close_image()];
    for k in 0..MAX_VISIBLE {
        quads.extend((0..QUADS_PER_CARD).map(|q| s.quad(k, q)));
        images.extend([s.icon_image(k), s.big_image(k)]);
    }
    for (all, base, len) in [
        (&mut quads, s.quad, QUAD_SLOTS),
        (&mut images, s.image, IMAGE_SLOTS),
    ] {
        all.sort_unstable();
        let n = all.len();
        all.dedup();
        assert_eq!(all.len(), n);
        assert_eq!((all[0], all[n - 1]), (base, base + len - 1));
    }
    assert_eq!(s.text + TEXT_SLOTS - 1, 300 + MAX_VISIBLE - 1);
}
