use super::cover::placed_view;
use super::*;

const A: &str = "\\\\.\\DISPLAY1";
const B: &str = "\\\\.\\DISPLAY2";

/// An auto-hiding dock on `device` that is hidden (the game covers it) or shown.
fn dock(left: i32, hidden: bool) -> View {
    let mut v = placed_view(left);
    v.ah = Some(autohide::Machine::with(hidden, false, false, true));
    v
}

/// What `DockUi::start_on` asks of each dock: its rule's answer for "Start is open on `start`".
fn start_on(docks: &mut [(&str, View)], start: Option<&str>) -> Vec<Option<autohide::Out>> {
    docks
        .iter_mut()
        .map(|(device, v)| v.start_out(autohide::start_on_monitor(start, device)))
        .collect()
}

const REVEAL: Option<autohide::Out> = Some(autohide::Out {
    slide: Some(autohide::SHOWN),
    timer: autohide::Timer::Cancel,
});

#[test]
fn start_opening_on_b_reveals_only_the_dock_on_b() {
    let mut docks = [(A, dock(0, true)), (B, dock(2560, true))];
    assert_eq!(start_on(&mut docks, Some(B)), [None, REVEAL]);
    assert!(docks[0].1.is_hidden(), "A's dock stays down");
    assert_eq!(docks[1].1.ah.unwrap().phase(), autohide::Phase::Revealing);
    // A foreground event that says the same again changes nothing.
    assert_eq!(start_on(&mut docks, Some(B)), [None, None]);
}

#[test]
fn start_closing_hands_the_dock_back_to_its_rule() {
    let mut docks = [(A, dock(0, true)), (B, dock(2560, true))];
    start_on(&mut docks, Some(B));
    docks[1].1.ah.as_mut().unwrap().done();
    // Start closes: the game still covers B's dock, the cursor is elsewhere: the leave time starts.
    let out = start_on(&mut docks, None);
    assert_eq!(out[0], None);
    assert_eq!(
        out[1],
        Some(autohide::Out {
            slide: None,
            timer: autohide::Timer::Arm
        })
    );
    // The cursor on the dock: it stays.
    let mut held = [(B, dock(2560, true))];
    held[0].1.ah = Some(autohide::Machine::with(true, true, false, true));
    start_on(&mut held, Some(B));
    held[0].1.ah.as_mut().unwrap().done();
    let out = start_on(&mut held, None);
    assert_eq!(out[0].map(|o| o.timer), Some(autohide::Timer::Keep));
}

#[test]
fn a_dock_that_is_not_autohide_ignores_start() {
    let mut off = placed_view(0);
    assert!(off.ah.is_none());
    assert_eq!(off.start_out(true), None);
    assert_eq!(off.start_out(false), None);
    // It remembers Start for the day the mode is switched on.
    off.start_out(true);
    let (m, _) = off.new_machine(&dodge::Fronts::of(dodge::Front::Keep));
    assert_eq!(m.phase(), autohide::Phase::Shown);
    let mut m = m;
    assert_eq!(m.settle().timer, autohide::Timer::Keep, "Start holds it up");
}
