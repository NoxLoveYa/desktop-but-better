use super::*;

const TILE_W: i32 = 100;
const TILE_H: i32 = 88;

/// Three places side by side from (100, 100).
fn rect(i: usize) -> Option<RectI> {
    (i < 3).then(|| {
        let left = 100 + i as i32 * TILE_W;
        RectI::new(left, 100, left + TILE_W, 100 + TILE_H)
    })
}

fn pressed_on(tile: usize) -> Drag {
    let mut d = Drag::new(4);
    let r = rect(tile).unwrap();
    d.press(tile, r.left + 30, r.top + 20, r);
    d
}

#[test]
fn a_press_is_not_a_drag_until_the_pointer_moves_past_the_threshold() {
    let mut d = pressed_on(0);
    assert_eq!(d.pressed(), Some(0));
    assert!(!d.dragging());
    assert!(!d.moved(132, 120, None, 3), "2 px: still a click");
    assert!(!d.dragging());
    assert!(d.moved(140, 120, None, 3), "10 px: the tile lifts");
    assert!(d.dragging());
}

#[test]
fn a_release_without_a_drag_is_a_click_and_drops_nothing() {
    let mut d = pressed_on(1);
    assert_eq!(d.release(), None);
    assert_eq!(d.pressed(), None);
}

#[test]
fn dropping_a_lifted_tile_over_another_place_gives_the_move() {
    let mut d = pressed_on(0);
    d.moved(150, 130, None, 3);
    assert!(d.moved(260, 130, Some(2), 3));
    assert_eq!(d.release(), Some((0, 2)));
    assert!(!d.dragging());
}

#[test]
fn dropping_a_tile_back_where_it_was_moves_nothing() {
    let mut d = pressed_on(1);
    d.moved(260, 130, Some(2), 3);
    d.moved(160, 130, Some(1), 3);
    assert_eq!(d.release(), None);
}

#[test]
fn the_other_tiles_make_room_in_the_preview_order() {
    // Tile 0 over place 2: tiles 1 and 2 shift one place back.
    assert_eq!([0, 1, 2].map(|t| place_of(t, 0, 2)), [2, 0, 1]);
    // Tile 2 over place 0: tiles 0 and 1 shift one place on.
    assert_eq!([0, 1, 2].map(|t| place_of(t, 2, 0)), [1, 2, 0]);
    assert_eq!([0, 1, 2].map(|t| place_of(t, 1, 1)), [0, 1, 2]);
}

#[test]
fn cancelling_a_drag_restores_the_order_and_drops_nothing() {
    let mut d = pressed_on(0);
    d.moved(150, 130, None, 3);
    d.moved(260, 130, Some(2), 3);
    assert!(d.sliding(), "the others started to slide");
    assert!(d.cancel());
    assert!(!d.dragging() && !d.sliding());
    assert_eq!(d.release(), None, "nothing to drop after the cancel");
    let places = d.places(3, &rect);
    assert!(places.iter().all(|p| *p == TilePlace::REST), "{places:?}");
    assert!(!d.cancel(), "nothing left to cancel");
}

#[test]
fn the_lifted_tile_follows_the_pointer_at_110_percent() {
    let mut d = pressed_on(0);
    d.moved(150, 130, None, 3);
    d.moved(300, 160, None, 3);
    let places = d.places(3, &rect);
    let lifted = places[0];
    assert!(lifted.lifted);
    assert_eq!(lifted.scale, LIFT_SCALE);
    // The grab was 30 px right and 20 px down of the tile's corner.
    assert_eq!(lifted.dx, (300 - 30 - 100) as f32);
    assert_eq!(lifted.dy, (160 - 20 - 100) as f32);
    assert!(!places[1].lifted && places[1].scale == 1.0);
}

#[test]
fn the_other_tiles_slide_for_150_ms_and_the_run_ends() {
    let mut d = pressed_on(0);
    d.moved(150, 130, None, 3);
    d.moved(260, 130, Some(2), 3);
    // The first tick starts the slides: the tiles are still at the place they left.
    assert!(d.tick(1_000));
    let at_start = d.places(3, &rect);
    assert_eq!(at_start[1].dx, 0.0, "tile 1 has not moved yet");
    d.tick(1_000 + 75 * 10_000);
    let mid = d.places(3, &rect);
    assert!(
        mid[1].dx < 0.0 && mid[1].dx > -(TILE_W as f32),
        "{:?}",
        mid[1]
    );
    d.tick(1_000 + 160 * 10_000);
    assert!(!d.sliding());
    let end = d.places(3, &rect);
    assert_eq!(end[1].dx, -(TILE_W as f32), "tile 1 sits in place 0");
    assert_eq!(end[2].dx, -(TILE_W as f32), "tile 2 sits in place 1");
}

#[test]
fn finish_now_ends_the_slides_at_their_places() {
    let mut d = pressed_on(0);
    d.moved(150, 130, None, 3);
    d.moved(260, 130, Some(2), 3);
    assert!(d.tick(i64::MAX));
    assert!(!d.sliding());
}

#[test]
fn a_pointer_over_no_tile_leaves_the_preview_as_it_was() {
    let mut d = pressed_on(0);
    d.moved(150, 130, None, 3);
    d.moved(260, 130, Some(2), 3);
    d.moved(900, 900, None, 3);
    assert_eq!(d.release(), Some((0, 2)));
}
