use super::*;

/// The popover with the playing session 1 shown and the given others.
fn with_others(others: Vec<Session>) -> Media {
    show(snap(session(1, Status::Playing), others));
    popover(96)
}

#[test]
fn the_list_appears_with_two_or_more_players_and_has_one_row_each() {
    assert!(with_others(vec![]).layout.rows.is_empty());
    for n in 1..=4 {
        let m = with_others((2..2 + n).map(|i| session(i, Status::Paused)).collect());
        assert_eq!(m.layout.rows.len(), n as usize);
        assert!(m.layout.others_header.is_some());
    }
    // The model gives at most four; a longer list never makes a fifth row.
    let m = with_others((2..9).map(|i| session(i, Status::Paused)).collect());
    assert_eq!(m.layout.rows.len(), 4);
}

#[test]
fn a_click_on_a_row_picks_that_player_and_the_popover_stays_open() {
    let mut m = with_others(vec![
        session(2, Status::Paused),
        session(3, Status::Playing),
    ]);
    let row = m.layout.rows[1];
    // On the left part of the row (the cover, the text), not on its button.
    let (x, y) = at(&m, row.x + 40, row.y + row.h / 2);
    assert_eq!(m.hit(x, y), Some(Target::Row(1)));
    press(&mut m, x, y);
    let r = release(&mut m, x, y);
    assert!(!r.close);
    assert_eq!(acts(), [Act::Pick(3)]);
}

#[test]
fn a_rows_button_plays_or_pauses_it_without_picking() {
    let mut m = with_others(vec![
        session(2, Status::Paused),
        session(3, Status::Playing),
    ]);
    let (first, second) = (m.layout.row_play[0], m.layout.row_play[1]);
    let (x, y) = centre(&m, first);
    assert_eq!(m.hit(x, y), Some(Target::RowPlay(0)));
    click(&mut m, first);
    click(&mut m, second);
    assert_eq!(
        acts(),
        [
            Act::CommandFor(2, Command::PlayPause),
            Act::CommandFor(3, Command::PlayPause)
        ]
    );
}

#[test]
fn a_row_whose_player_has_no_play_control_has_a_dead_button() {
    let mut other = session(2, Status::Paused);
    other.controls = Controls::NONE;
    let mut m = with_others(vec![other]);
    let r = m.layout.row_play[0];
    let (x, y) = centre(&m, r);
    assert_eq!(m.hit(x, y), None);
    click(&mut m, r);
    assert!(acts().is_empty());
    // The row itself still picks.
    let row = m.layout.rows[0];
    let (x, y) = at(&m, row.x + 60, row.y + row.h / 2);
    assert_eq!(m.hit(x, y), Some(Target::Row(0)));
}

#[test]
fn rows_have_a_plate_and_a_subtitle_with_the_status() {
    use super::super::rules::row_subtitle;
    assert_eq!(
        row_subtitle("Firefox", Status::Playing),
        "Firefox \u{b7} Playing"
    );
    assert_eq!(
        row_subtitle("Firefox", Status::Paused),
        "Firefox \u{b7} Paused"
    );
    assert_eq!(
        row_subtitle("Firefox", Status::Stopped),
        "Firefox \u{b7} Stopped"
    );
    assert_eq!(row_subtitle("Firefox", Status::Changing), "Firefox");
    let mut m = with_others(vec![session(2, Status::Paused)]);
    let (x, y) = centre(&m, m.layout.rows[0]);
    m.event(Event::MouseMove { x: x - 60, y });
    assert_eq!(m.hover, Some(Target::Row(0)));
    let r = press(&mut m, x - 60, y);
    assert!(r.redraw);
    assert_eq!(m.pressed, Some(Target::Row(0)));
}

#[test]
fn the_list_follows_the_players_coming_and_going() {
    let mut m = with_others(vec![session(2, Status::Paused)]);
    m.focus = Some(Target::Row(0));
    let tall = m.glass.height();
    show(snap(session(1, Status::Playing), vec![]));
    let r = m.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!(m.focus, None, "the focused row is gone");
    assert!(m.glass.height() < tall);
    assert!(m.layout.rows.is_empty());
    // The hover over the old rows is dropped with them.
    show(snap(
        session(1, Status::Playing),
        vec![session(2, Status::Paused), session(3, Status::Paused)],
    ));
    m.hover = Some(Target::Open);
    m.external_changed();
    assert_eq!((m.layout.rows.len(), m.hover), (2, None));
}

#[test]
fn a_larger_popover_asks_for_a_larger_cover_box_only_while_open() {
    let mut m = with_others(vec![]);
    m.opened();
    acts();
    show(snap(
        session(1, Status::Playing),
        vec![session(2, Status::Paused)],
    ));
    m.external_changed();
    assert!(acts().is_empty(), "the scale did not change");
    // A work area too small for five players: the scale shrinks and the cover box follows.
    let small = Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 650,
    };
    let anchor = Anchor::Below(Rect {
        left: 900,
        top: 5,
        right: 1000,
        bottom: 32,
    });
    show(snap(session(1, Status::Playing), vec![]));
    let mut m = Media::with(anchor, small, 96, hooks());
    m.opened();
    acts();
    show(snap(
        session(1, Status::Playing),
        (2..6).map(|i| session(i, Status::Paused)).collect(),
    ));
    m.external_changed();
    assert!(m.dpi < 96);
    assert_eq!(acts(), [Act::CoverPx(Some(m.cover_px()))]);
    assert!(m.cover_px() < 272);
}
