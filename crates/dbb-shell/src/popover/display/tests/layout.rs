use super::*;
use crate::popover::display::layout::{percent_at, thumb_size, thumb_x, DisplaySpec, Spec};

fn widths() -> Widths {
    Widths {
        percent: 60,
        name: 120,
        pill: 28,
        rows: 110,
        lines: 200,
    }
}

fn one(pill: bool, track: bool, note: bool) -> DisplaySpec {
    DisplaySpec { pill, track, note }
}

fn spec(displays: &[DisplaySpec], modes: usize) -> Spec {
    Spec {
        intro: false,
        displays: displays.to_vec(),
        modes,
        mode_line: false,
    }
}

fn inside(l: &Layout, r: IRect) -> bool {
    r.x >= 0 && r.y >= 0 && r.x + r.w <= l.w && r.y + r.h <= l.h
}

/// Every box of the layout, for the "inside and in order" checks.
fn boxes(l: &Layout) -> Vec<IRect> {
    let mut all = vec![l.title, l.pin, l.settings];
    for d in &l.displays {
        all.extend([d.name, d.row]);
        all.extend(d.pill);
        all.extend(d.note);
    }
    all.extend(&l.separators);
    all.extend(&l.modes);
    all.extend(l.mode_header);
    all.extend(l.mode_line);
    all
}

#[test]
fn one_two_and_three_displays_stack_downwards_inside_the_glass() {
    let mut heights = Vec::new();
    for n in 1..=3 {
        let l = Layout::new(96, widths(), &spec(&vec![one(true, true, false); n], 4));
        assert_eq!(l.displays.len(), n);
        assert!(boxes(&l).into_iter().all(|r| inside(&l, r)), "{n} displays");
        // The displays are in order, each below the one before, and the settings row ends the list.
        for pair in l.displays.windows(2) {
            assert!(pair[1].name.y >= pair[0].row.y + pair[0].row.h);
        }
        assert!(l.settings.y >= l.modes[3].y + l.modes[3].h);
        heights.push(l.h);
        // Between displays, before the mode block and before the settings row.
        assert_eq!(l.separators.len(), (n - 1) + 2, "{n} displays");
    }
    assert!(heights[0] < heights[1] && heights[1] < heights[2]);
}

#[test]
fn the_pin_ends_the_title_row_and_the_pill_ends_the_name_row() {
    let l = Layout::new(96, widths(), &spec(&[one(true, true, false)], 0));
    assert_eq!(l.pin.x + l.pin.w, l.title.x + l.title.w);
    let d = &l.displays[0];
    let pill = d.pill.expect("a pill");
    assert!(pill.x + pill.w <= d.name.x + d.name.w);
    assert!(pill.y >= d.name.y && pill.y + pill.h <= d.name.y + d.name.h);
}

#[test]
fn a_display_without_hdr_has_no_pill_and_an_unsupported_one_no_slider() {
    let l = Layout::new(
        96,
        widths(),
        &spec(&[one(false, false, false), one(true, true, true)], 0),
    );
    let (plain, full) = (&l.displays[0], &l.displays[1]);
    assert!(plain.pill.is_none() && plain.band.is_none() && plain.note.is_none());
    assert!(full.pill.is_some() && full.band.is_some() && full.note.is_some());
    // The dim line is a row high, the slider row is taller.
    assert!(plain.row.h < full.row.h);
    assert_eq!(l.target_at(plain.row.x + 40, plain.row.y + 4), None);
}

#[test]
fn a_remote_session_has_a_line_and_the_settings_row_only() {
    let l = Layout::new(
        96,
        widths(),
        &Spec {
            intro: true,
            ..Spec::default()
        },
    );
    assert!(l.intro.is_some() && l.displays.is_empty() && l.modes.is_empty());
    assert!(l.mode_header.is_none() && l.mode_line.is_none());
    assert_eq!(l.separators.len(), 1, "one rule above the settings row");
    let intro = l.intro.unwrap();
    assert!(intro.y >= l.title.y + l.title.h);
    assert!(l.settings.y >= intro.y + intro.h);
    assert!(boxes(&l).into_iter().all(|r| inside(&l, r)));
}

#[test]
fn the_mode_block_is_left_out_when_it_has_no_rows() {
    let with = Layout::new(96, widths(), &spec(&[one(false, true, false)], 4));
    let without = Layout::new(96, widths(), &spec(&[one(false, true, false)], 0));
    assert!(with.mode_header.is_some() && with.modes.len() == 4);
    assert!(without.mode_header.is_none() && without.modes.is_empty());
    assert!(without.h < with.h);
    assert_eq!(without.separators.len(), 1);
    // The line under the rows only exists with the rows.
    let line = Layout::new(
        96,
        widths(),
        &Spec {
            mode_line: true,
            ..spec(&[one(false, true, false)], 4)
        },
    );
    assert!(line.mode_line.is_some() && line.h > with.h);
}

#[test]
fn the_width_follows_the_text_between_the_minimum_and_the_maximum() {
    let narrow = Layout::new(96, Widths::default(), &spec(&[one(true, true, false)], 4));
    assert_eq!(narrow.w, MIN_W);
    let wide = Layout::new(
        96,
        Widths {
            lines: 5000,
            rows: 5000,
            ..widths()
        },
        &spec(&[one(true, true, false)], 4),
    );
    assert_eq!(wide.w, MAX_W);
    // At 200 % everything doubles.
    let big = Layout::new(192, widths(), &spec(&[one(true, true, false)], 4));
    assert!(big.w > narrow.w && big.h > narrow.h);
}

#[test]
fn the_pointer_finds_the_slider_the_pill_the_modes_and_the_settings_row() {
    let l = Layout::new(
        96,
        widths(),
        &spec(&[one(true, true, false), one(false, true, false)], 4),
    );
    let at = |r: IRect| {
        let [x, y] = r.centre();
        l.target_at(x as i32, y as i32)
    };
    assert_eq!(at(l.displays[0].pill.unwrap()), Some(Target::Pill(0)));
    assert_eq!(at(l.displays[0].band.unwrap()), Some(Target::Slider(0)));
    assert_eq!(at(l.displays[1].band.unwrap()), Some(Target::Slider(1)));
    assert_eq!(at(l.modes[2]), Some(Target::Mode(2)));
    assert_eq!(at(l.settings), Some(Target::Settings));
    assert_eq!(at(l.title), None);
    for t in [
        Target::Pill(0),
        Target::Slider(1),
        Target::Mode(3),
        Target::Settings,
    ] {
        assert!(l.rect(t).w > 0, "{t:?}");
    }
}

#[test]
fn the_track_lies_inside_the_band_between_the_sun_and_the_percent() {
    let l = Layout::new(96, widths(), &spec(&[one(false, true, false)], 0));
    let d = &l.displays[0];
    let band = d.band.unwrap();
    assert!(band.x >= d.sun.x + d.sun.w);
    assert!(band.x + band.w <= d.percent.x);
    assert!(d.track.x >= band.x && d.track.x + d.track.w <= band.x + band.w);
    assert!(d.track.w > 0 && d.track.h >= 1);
}

#[test]
fn the_slider_maths_round_clamp_and_scale() {
    assert_eq!(percent_at(100, 100, 200), 0);
    assert_eq!(percent_at(300, 100, 200), 100);
    assert_eq!(percent_at(200, 100, 200), 50);
    assert_eq!(percent_at(-50, 100, 200), 0, "left of the track");
    assert_eq!(percent_at(9999, 100, 200), 100, "right of the track");
    assert_eq!(
        percent_at(101, 100, 300),
        0,
        "rounds to the nearest percent"
    );
    assert_eq!(percent_at(103, 100, 300), 1);
    assert_eq!(percent_at(150, 100, 0), 0, "no track");
    assert_eq!(thumb_x(0, 100, 200), 100.0);
    assert_eq!(thumb_x(50, 100, 200), 200.0);
    assert_eq!(thumb_x(100, 100, 200), 300.0);
    assert_eq!(thumb_x(250, 100, 200), 300.0, "clamped");
    assert_eq!(thumb_size(16, false), 16);
    assert_eq!(thumb_size(16, true), 20);
}
