use super::*;

fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
    Rect {
        left: l,
        top: t,
        right: rr,
        bottom: b,
    }
}

#[test]
fn only_reserve_is_an_app_bar_and_the_other_modes_float_in_the_strip_they_would_have_had() {
    assert!(reserves(DockSpace::Reserve));
    assert!(!reserves(DockSpace::Overlay) && !reserves(DockSpace::Autohide));
    // Not registered: the strip is cut from the whole monitor, so the window sits where it does in `reserve` with
    // nothing else on that edge.
    let monitor = r(0, 0, 2560, 1440);
    let strip = crate::appbar::cut(crate::bar::Edge::Bottom, monitor, 85);
    assert_eq!(strip, r(0, 1355, 2560, 1440));
}

#[test]
fn the_slide_takes_the_window_top_to_the_monitor_bottom() {
    // Window (taskbar hidden, strip to the monitor's bottom edge): 1440 tall monitor.
    let w = r(100, 1300, 700, 1440);
    assert_eq!(slid(w, 1440, 0.0), w);
    assert_eq!(slid(w, 1440, 1.0), r(100, 1440, 700, 1580));
    assert_eq!(slid(w, 1440, 0.5), r(100, 1370, 700, 1510));
    assert_eq!(
        slid(w, 1440, 2.0),
        slid(w, 1440, 1.0),
        "past the end stays at the end"
    );
    assert_eq!(slid(w, 1440, -1.0), w);
}

#[test]
fn a_window_that_is_already_below_the_edge_does_not_move() {
    let w = r(0, 1500, 10, 1600);
    assert_eq!(slid(w, 1440, 1.0), w);
}

#[test]
fn the_input_spans_are_cut_to_what_shows_on_the_monitor() {
    let mon = r(0, 0, 2560, 1440);
    let spans = vec![(0, 10, 600, 40), (10, 40, 590, 70), (20, 70, 580, 100)];
    assert_eq!(clip_spans(spans.clone(), None), spans, "no clip: all of it");
    // The window is half down: its top 70 rows show.
    let half = clip(slid(r(100, 1300, 700, 1440), 1440, 0.5), mon);
    assert_eq!(
        clip_spans(spans.clone(), half),
        [(0, 10, 600, 40), (10, 40, 590, 70)],
        "the rows below the edge take nothing"
    );
    // A span the edge cuts is shortened.
    let low = r(0, 0, 600, 55);
    assert_eq!(
        clip_spans(spans.clone(), Some(low)),
        [(0, 10, 600, 40), (10, 40, 590, 55)]
    );
    let gone = clip(slid(r(100, 1300, 700, 1440), 1440, 1.0), mon);
    assert!(
        clip_spans(spans, gone).is_empty(),
        "nothing shows: no input"
    );
}

#[test]
fn the_clip_shows_what_is_still_above_the_monitor_bottom() {
    let mon = r(-2560, 0, 0, 1440);
    let at_rest = r(-1500, 1300, -900, 1440);
    assert_eq!(clip(at_rest, mon), None, "inside: no clip");
    // With the taskbar visible the window ends 48 px above the edge: a small slide still needs no clip.
    assert_eq!(clip(slid(r(-1500, 1252, -900, 1392), 1440, 0.1), mon), None);
    let half = slid(at_rest, 1440, 0.5);
    assert_eq!(
        clip(half, mon),
        Some(r(0, 0, 600, 70)),
        "the upper half of the window shows"
    );
    let gone = slid(at_rest, 1440, 1.0);
    assert_eq!(clip(gone, mon), Some(r(0, 0, 600, 0)), "nothing shows");
}
