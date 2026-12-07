use super::cover::placed_view;
use super::cursor::window_of;
use super::*;
use crate::dock::autohide::Machine;

/// A placed auto-hiding view whose rule is `m`.
fn view_with(m: Machine) -> View {
    let mut v = placed_view(0);
    v.ah = Some(m);
    v
}

fn shown() -> Machine {
    Machine::new(false)
}

fn hidden() -> Machine {
    Machine::new(true)
}

#[test]
fn the_zone_is_the_setting_tall_and_a_margin_wider_than_the_glass_at_rest() {
    let v = view_with(hidden());
    let (zone, glass) = (v.trigger_zone().unwrap(), v.rest_glass().unwrap());
    assert_eq!(zone.bounds.height(), 8, "the default: 8 px at 96 dpi");
    assert_eq!(zone.bounds.bottom, v.monitor.bottom);
    assert_eq!(zone.bounds.left, glass.left - 16);
    assert_eq!(zone.bounds.right, glass.right + 16);
    assert_eq!(zone.cutout, None, "a hidden dock has its whole band");
}

#[test]
fn the_zone_follows_the_setting_the_monitors_dpi_and_the_monitor() {
    let mut v = view_with(hidden());
    v.settings.reveal_zone_px = 20;
    assert_eq!(v.trigger_zone().unwrap().bounds.height(), 20);
    // 150 % monitor: logical pixels of the screen; the dock's own scale (`dock.scale`) is not part of it.
    v.mon_dpi = 144;
    assert_eq!(v.trigger_zone().unwrap().bounds.height(), 30);
    v.settings.scale = 1.5;
    assert_eq!(v.trigger_zone().unwrap().bounds.height(), 30);
    let first = v.rest_glass().unwrap();
    // The same dock on the monitor to the left: the band moved with it.
    let left = {
        let mut other = placed_view(-2560);
        other.ah = Some(hidden());
        other.settings.reveal_zone_px = 20;
        other.mon_dpi = 144;
        other.trigger_zone().unwrap().bounds
    };
    let here = v.trigger_zone().unwrap().bounds;
    assert_eq!(left.left, here.left - 2560);
    assert_eq!(left.right, here.right - 2560);
    assert_eq!(first.left - 24, here.left, "24 px = 16 logical at 150 %");
}

#[test]
fn the_zone_follows_the_width_of_the_dock() {
    let mut v = view_with(hidden());
    let narrow = v.trigger_zone().unwrap().bounds;
    v.kinds = icons(3);
    v.geom = Some(geometry(&v.settings, 96, &v.kinds, 2542.0));
    let fewer = v.trigger_zone().unwrap().bounds;
    assert!(fewer.width() < narrow.width());
    assert_eq!(fewer.left + fewer.right, narrow.left + narrow.right);
}

#[test]
fn a_settled_dock_takes_its_glass_back_and_a_sliding_one_keeps_the_band_whole() {
    for (m, hole) in [
        (hidden(), false),
        (shown(), true),
        // Up, on its way: the trigger keeps the cursor while the glass rises under it.
        (
            {
                let mut m = hidden();
                m.over(true);
                m
            },
            false,
        ),
        // Going down.
        (
            {
                let mut m = shown();
                m.over(false);
                m.timer();
                m
            },
            false,
        ),
    ] {
        let v = view_with(m);
        assert_eq!(v.trigger_zone().unwrap().cutout.is_some(), hole, "{m:?}");
    }
    // A band that stays in the gap under the glass has no glass to give back.
    let mut v = view_with(shown());
    v.settings.reveal_zone_px = 6;
    assert_eq!(v.trigger_zone().unwrap().cutout, None);
}

#[test]
fn the_slide_is_on_its_way_in_the_two_moving_phases_only() {
    let mut m = hidden();
    assert!(!view_with(m).is_sliding());
    m.over(true);
    assert_eq!(m.phase(), autohide::Phase::Revealing);
    assert!(view_with(m).is_sliding());
    m.done();
    assert!(!view_with(m).is_sliding(), "shown");
    assert!(!placed_view(0).is_sliding(), "not in the mode");
}

#[test]
fn the_cursor_is_in_the_input_region_of_the_glass_and_of_the_raised_icons_while_hovered() {
    let mut v = view_with(shown());
    let g = crate::dock::piece(&v.geom.unwrap().metrics).rect;
    let w = window_of(&v);
    // Window pixels in, screen pixels out.
    let holds = |v: &View, x: i32, y: i32| v.input_holds(w, w.left + x, w.top + y);
    let (mid, below) = ((g.left + g.right) / 2, g.bottom);
    assert!(holds(&v, mid, g.top + 5));
    assert!(!holds(&v, mid, below), "the bottom edge is exclusive");
    assert!(!holds(&v, g.left - 1, g.top + 5));
    // Above the glass is the raised icons' place, in the input region only while the dock is hovered.
    assert!(!holds(&v, mid, g.top - 10));
    v.hover_bounds = Some((g.left, g.top - 20, g.right, g.bottom));
    assert!(holds(&v, mid, g.top - 10));
}
