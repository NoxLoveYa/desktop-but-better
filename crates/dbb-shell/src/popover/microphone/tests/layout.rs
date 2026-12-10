//! The boxes, the hits and the focus ring.

use super::*;
use crate::popover::microphone::layout::{MAX_W, MIN_W};

#[test]
fn the_popover_is_as_wide_as_its_rows_need_between_the_minimum_and_the_maximum() {
    let m = popover(0.8, false);
    assert!(m.layout.w >= px(MIN_W, 96) && m.layout.w <= px(MAX_W, 96));
    // A long input name widens it up to the maximum, never past it.
    system(
        0.5,
        false,
        &[(
            "A very long microphone name that no row can hold in the least room",
            DeviceKind::Headset,
            true,
        )],
    );
    let wide = open();
    assert_eq!(wide.layout.w, px(MAX_W, 96));
    // The sizes scale with the dpi.
    system(0.5, false, &DEFAULTS);
    let big = open_at(work(), 192);
    assert!(big.layout.w >= px(MIN_W, 192));
    assert!(big.layout.h > open().layout.h);
}

#[test]
fn the_rows_are_stacked_without_gaps_or_overlaps_inside_the_glass() {
    let mut m = popover(0.8, false);
    click(&mut m, Target::Current);
    let l = &m.layout;
    let mut rows: Vec<IRect> = vec![l.current];
    rows.extend(l.list.iter().map(|b| b.row));
    rows.push(l.header);
    rows.extend(l.users.iter().map(|u| u.row));
    rows.extend([l.sound, l.privacy]);
    for pair in rows.windows(2) {
        assert!(pair[0].y + pair[0].h <= pair[1].y, "{pair:?}");
    }
    let last = l.privacy;
    assert_eq!(l.h, last.y + last.h + px(style::PAD, 96));
    assert_eq!(l.separators.len(), 3);
    assert!(rows.iter().all(|r| r.x >= 0 && r.x + r.w <= l.w));
}

#[test]
fn nobody_capturing_shows_the_line_that_says_so_instead_of_rows() {
    system(0.8, false, &DEFAULTS);
    let m = open();
    assert!(m.layout.users.is_empty());
    let empty = m.layout.empty.expect("the empty line");
    assert_eq!(empty.h, px(style::ROW_H, 96));
    let busy = popover(0.8, false);
    assert!(busy.layout.empty.is_none());
    assert_eq!(busy.layout.users.len(), 2);
    assert_eq!(busy.layout.h - m.layout.h, px(style::ROW_H, 96));
}

#[test]
fn what_lies_under_a_point() {
    let mut m = popover(0.8, false);
    for (t, want) in [
        (Target::Mute, Target::Mute),
        (Target::Track, Target::Track),
        (Target::Current, Target::Current),
        (Target::User(0), Target::User(0)),
        (Target::User(1), Target::User(1)),
        (Target::Sound, Target::Sound),
        (Target::Privacy, Target::Privacy),
    ] {
        let (x, y) = at(&m, t);
        assert_eq!(m.target_at(x, y), Some(want), "{t:?}");
    }
    // The ignore button is inside its row and wins there.
    let (x, y) = at(&m, Target::UserButton(1));
    assert_eq!(m.target_at(x, y), Some(Target::UserButton(1)));
    // Outside the glass nothing is hit.
    assert_eq!(m.target_at(m.glass.left - 5, m.glass.top - 5), None);
    // An open list has its rows and hide buttons.
    click(&mut m, Target::Current);
    let (x, y) = at(&m, Target::List(0));
    assert_eq!(m.target_at(x, y), Some(Target::List(0)));
    let (x, y) = at(&m, Target::ListButton(0));
    assert_eq!(m.target_at(x, y), Some(Target::ListButton(0)));
}

#[test]
fn an_app_with_no_image_name_has_no_ignore_button() {
    system(0.8, false, &DEFAULTS);
    users(vec![MicUser {
        image: None,
        ..user("pid-only", false)
    }]);
    let m = open();
    assert!(!m.layout.users[0].has_button);
    let (x, y) = screen(&m, m.layout.users[0].button);
    assert_eq!(m.target_at(x, y), Some(Target::User(0)));
    assert!(!m.actionable(Target::UserButton(0)));
}

#[test]
fn the_ring_runs_slider_mute_input_list_apps_links() {
    let mut m = popover(0.8, false);
    assert_eq!(
        m.layout.ring(),
        [
            Target::Track,
            Target::Mute,
            Target::Current,
            Target::User(0),
            Target::User(1),
            Target::Sound,
            Target::Privacy
        ]
    );
    click(&mut m, Target::Current);
    let ring = m.layout.ring();
    let at_current = ring.iter().position(|t| *t == Target::Current).unwrap();
    assert_eq!(ring[at_current + 1], Target::List(0));
    assert!(ring.contains(&Target::User(1)));
    // The ring has no hide or ignore buttons: they are reached by the keys `H` and `I`.
    assert!(ring
        .iter()
        .all(|t| !matches!(t, Target::ListButton(_) | Target::UserButton(_))));
}

#[test]
fn a_single_input_has_no_list_to_open() {
    system(0.8, false, &[("Headset", DeviceKind::Headset, true)]);
    let m = open();
    assert!(!m.layout.expandable);
    assert!(!m.layout.ring().contains(&Target::Current));
    let (x, y) = at(&m, Target::Current);
    assert_eq!(m.target_at(x, y), None, "the row does not answer");
}

#[test]
fn a_small_work_area_gives_up_apps_then_inputs_to_fit() {
    let mut m = popover(0.8, false);
    click(&mut m, Target::Current);
    let tall = m.layout.h;
    assert_eq!(m.view.users.len(), 2);
    // Room for the whole popover but one row: the apps give way first (down to one), then the inputs.
    let small = Rect {
        top: 37,
        bottom: 37 + tall - 10 + px(style::ANCHOR_GAP, 96),
        ..work()
    };
    let mut fitted = open_at(small, 96);
    fitted.expanded = true;
    fitted.rebuild();
    assert_eq!(fitted.view.users.len(), 1);
    assert!(fitted.layout.h < tall);
    // Hardly any room: one app and one input stay, the rest is "More in Sound settings…".
    let tiny = Rect {
        bottom: 37 + 100,
        ..small
    };
    let mut squeezed = open_at(tiny, 96);
    squeezed.expanded = true;
    squeezed.rebuild();
    assert_eq!(squeezed.view.users.len(), 1);
    assert_eq!(listed_ids(&squeezed).len(), 1);
    assert!(squeezed.view.list.iter().any(|r| r.kind == RowKind::More));
}
