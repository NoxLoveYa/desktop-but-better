//! The media item beside the row: how far it is from its place while the row moves, and when the pointer can reach it.

use super::*;

#[test]
fn the_media_item_is_out_of_the_pointers_reach_only_while_the_row_moves() {
    for item in [
        Item::MediaInfo,
        Item::MediaPrev,
        Item::MediaPlay,
        Item::MediaNext,
        Item::MediaVolume,
    ] {
        assert!(live(item, false) && !live(item, true), "{item:?}");
    }
}

/// The offset of the neighbours after the run has begun and after it has gone to `p`.
fn shift_at(m: &mut Motion, p: f32) -> f32 {
    m.set_progress(p);
    m.neighbour_shift()
}

#[test]
fn the_neighbours_do_not_shift_at_rest() {
    let mut m = at_rest(open(&[1, 2]));
    assert_eq!(m.neighbour_shift(), 0.0);
    // Nor when a layout is drawn at once, or a run is over.
    m.retarget(open(&[1, 2, 3]), false);
    assert_eq!(m.neighbour_shift(), 0.0);
    m.retarget(closed(), true);
    m.set_progress(1.0);
    assert_eq!(m.neighbour_shift(), 0.0);
    assert_eq!(Motion::default().neighbour_shift(), 0.0);
}

#[test]
fn an_icon_that_comes_slides_the_neighbours_from_the_old_edge_to_the_new() {
    let mut m = at_rest(open(&[1, 2]));
    m.retarget(open(&[1, 2, 3]), true);
    // The row grows by one slot (32 px) to the left: at the start the neighbours are 32 px right of where they end up.
    assert!(near(m.neighbour_shift(), PITCH), "{}", m.neighbour_shift());
    // The edge is the leftmost icon's plate, so it follows that icon as it slides.
    let mut last = PITCH;
    for step in 1..=9 {
        let p = step as f32 / 10.0;
        let shift = shift_at(&mut m, p);
        let left = pose(&m, 1).cx - SIDE / 2.0 - 7.0;
        assert!(
            near(shift, left - (ORIGIN - 40.0 - 2.0 * PITCH - 9.0 - 7.0)),
            "{p}"
        );
        assert!(shift < last && shift > 0.0, "slides toward its place");
        last = shift;
    }
    m.set_progress(1.0);
    assert_eq!(m.neighbour_shift(), 0.0);
}

#[test]
fn hiding_the_row_slides_the_neighbours_right_to_the_chevron() {
    let mut m = at_rest(open(&[1, 2, 3]));
    m.retarget(closed(), true);
    // Closed, the row is the chevron's plate: the three icons' plates (96 px) and the chevron's gap (9 px) go, so the
    // neighbours start 105 px left of where they end.
    let start = m.neighbour_shift();
    assert!(near(start, -(3.0 * PITCH + 9.0)), "{start}");
    let mut last = start;
    for step in 1..=9 {
        let shift = shift_at(&mut m, step as f32 / 10.0);
        assert!(
            shift >= last && shift <= 0.0,
            "moves right, never past its place"
        );
        last = shift;
    }
    m.set_progress(1.0);
    assert_eq!(m.neighbour_shift(), 0.0);
}

#[test]
fn showing_the_row_slides_the_neighbours_left_as_the_icons_come_out() {
    let mut m = at_rest(closed());
    m.retarget(open(&[1, 2, 3]), true);
    let start = m.neighbour_shift();
    assert!(start > 0.0, "they start where the closed row had them");
    let mut last = start;
    for step in 1..=9 {
        let shift = shift_at(&mut m, step as f32 / 10.0);
        assert!(shift <= last && shift >= 0.0);
        last = shift;
    }
    assert!(last < start);
}

#[test]
fn the_leftmost_icon_that_goes_lets_the_edge_pass_to_its_neighbour_without_a_jump() {
    let mut m = at_rest(open(&[1, 2, 3]));
    // Icon 1, at the left end, goes; 2 and 3 stay where they are.
    m.retarget(open(&[2, 3]), true);
    let start = m.neighbour_shift();
    assert!(near(start, -PITCH), "{start}");
    let mut last = start;
    for step in 1..=19 {
        let shift = shift_at(&mut m, step as f32 / 20.0);
        assert!(shift >= last - 1e-3 && shift <= 1e-3, "monotone, no jump");
        last = shift;
    }
    assert!(
        near(last, 0.0),
        "the edge is the neighbour's by the end of the fade"
    );
}

#[test]
fn a_retarget_mid_run_keeps_the_edge_where_it_is_drawn() {
    // The edge is a function of what is drawn: a new layout starts the run from it, so the neighbours do not jump.
    let mut m = at_rest(open(&[1, 2]));
    m.retarget(open(&[1, 2, 3]), true);
    m.set_progress(0.5);
    let before = m.neighbour_shift();
    m.retarget(open(&[1, 2, 3, 4]), true);
    // The final row is another slot wider; the drawn edge, final edge + shift, is the same as it was.
    assert!(near(m.neighbour_shift(), before + PITCH), "{before}");
}

fn media_inputs() -> Inputs {
    use crate::top_bar::media_row::MediaInputs;
    Inputs {
        window_w: 1920,
        media: Some(MediaInputs {
            title: "Song".into(),
            artist: None,
            cover: true,
            playing: true,
            prev: true,
            play: true,
            next: true,
            volume: true,
        }),
        ..inputs(None)
    }
}

#[test]
fn the_shift_at_the_start_is_the_distance_the_composed_media_item_moves() {
    let icons: Vec<IconView> = (1..=3).map(view).collect();
    let frame = |expanded| {
        let i = Inputs {
            tray: Some(TrayRow { expanded, icons: 3 }),
            ..media_inputs()
        };
        compose::compose(&i, &Fake)
    };
    let (shut, open) = (frame(false), frame(true));
    let island = |f: &Frame| f.media.expect("the item fits").island;
    let mut m = Motion::default();
    m.retarget(layout_of(&shut, &icons), true);
    assert!(matches!(
        m.retarget(layout_of(&open, &icons), true),
        Retarget::Started(_)
    ));
    // Drawn at the final place plus the shift, the item is where the closed row had it.
    let moved = island(&open).right as f32 + m.neighbour_shift();
    assert!(near(moved, island(&shut).right as f32), "{moved}");
    // Hiding it again starts where the open row had it.
    m.set_progress(1.0);
    m.retarget(layout_of(&shut, &icons), true);
    let moved = island(&shut).right as f32 + m.neighbour_shift();
    assert!(near(moved, island(&open).right as f32), "{moved}");
    m.set_progress(1.0);
    assert_eq!(m.neighbour_shift(), 0.0);
}
