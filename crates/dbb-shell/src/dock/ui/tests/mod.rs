use super::shared::{
    icon_request_px, launch_done, slide_end, take_launched, SlideCheck, SlideEnd, SlidePhase,
};
use super::*;
use std::{cell::RefCell, rc::Rc};

use crate::apps::icons::{IconCache, Notify};
use crate::apps::AppId;
use crate::dock::autohide;
use crate::dock::dodge;
use crate::dock::geometry;
use crate::dock::reorder::Strip;
use crate::monitors::MonitorDesc;
use dbb_config::DockSpace;
use dbb_config::{DockMonitor, HoverEffect, Pin};

fn icons(n: usize) -> Vec<Kind> {
    vec![Kind::Icon; n]
}

fn monitor(device: &str, left: i32, dpi: u32) -> MonitorDesc {
    MonitorDesc {
        device: device.into(),
        handle: left as isize,
        rect: Rect {
            left,
            top: 0,
            right: left + 2560,
            bottom: 1440,
        },
        dpi,
        refresh_hz: 60,
        primary: left == 0,
    }
}

#[test]
fn a_slide_goes_on_only_in_follow_and_to_a_monitor_that_is_still_there() {
    use SlideCheck::{Layout, Step};
    use SlidePhase::{In, Out};
    let two = [monitor("D1", 0, 96), monitor("D2", 2560, 96)];
    assert_eq!(
        slide_end(DockMonitor::Follow, Out, "D1", "D2", Step(&two)),
        None
    );
    // The mode changed mid-slide (follow -> all / primary): the slide ends, the docks stay one per device.
    for mode in [DockMonitor::All, DockMonitor::Primary] {
        assert_eq!(
            slide_end(mode, Out, "D1", "D2", Step(&two)),
            Some(SlideEnd::ModeChanged)
        );
        assert_eq!(
            slide_end(mode, In, "D1", "D2", Layout("D2")),
            Some(SlideEnd::ModeChanged)
        );
    }
    // The target was unplugged: no stale rectangle is registered.
    assert_eq!(
        slide_end(DockMonitor::Follow, Out, "D1", "D2", Step(&two[..1])),
        Some(SlideEnd::TargetGone)
    );
    // Mode first: both at once reports the mode.
    assert_eq!(
        slide_end(DockMonitor::All, Out, "D1", "D2", Step(&two[..1])),
        Some(SlideEnd::ModeChanged)
    );
    // Sliding in, the target was already taken: a missing monitor list entry no longer matters.
    assert_eq!(
        slide_end(DockMonitor::Follow, In, "D1", "D2", Step(&two[..1])),
        None
    );
}

#[test]
fn a_layout_for_another_monitor_ends_the_slide() {
    use SlideCheck::Layout;
    use SlidePhase::{In, Out};
    // Out: the dock is still on the old monitor; In: it is on the new one.
    assert_eq!(
        slide_end(DockMonitor::Follow, Out, "D1", "D2", Layout("D1")),
        None
    );
    assert_eq!(
        slide_end(DockMonitor::Follow, Out, "D1", "D2", Layout("D2")),
        Some(SlideEnd::MonitorChanged)
    );
    assert_eq!(
        slide_end(DockMonitor::Follow, In, "D1", "D2", Layout("D2")),
        None
    );
    assert_eq!(
        slide_end(DockMonitor::Follow, In, "D1", "D2", Layout("D1")),
        Some(SlideEnd::MonitorChanged)
    );
    assert_ne!(SlideEnd::ModeChanged.cause(), SlideEnd::TargetGone.cause());
}

#[test]
fn the_three_values_of_an_icon_have_distinct_ids_and_icons_do_not_collide() {
    let a = anim_id(0xABCD_EF12_3456_7890, SCALE);
    let b = anim_id(0xABCD_EF12_3456_7890, PRESS);
    let c = anim_id(0xABCD_EF12_3456_7890, BOUNCE);
    assert!(a != b && b != c && a != c);
    assert_ne!(anim_id(0x1000, SCALE), anim_id(0x1004, SCALE));
}

fn shared(pins: &[&str]) -> Shared {
    let pin = |p: &&str| Pin {
        path: Some((*p).into()),
        ..Pin::default()
    };
    let mut sh = Shared {
        icons: Rc::new(RefCell::new(IconCache::new(Notify { hwnd: 0, msg: 0 }))),
        settings: Dock {
            pinned: pins.iter().map(pin).collect(),
            ..Dock::default()
        },
        accent: crate::dock::render::DEFAULT_ACCENT,
        apps: Vec::new(),
        slots: Vec::new(),
        reordered: false,
        slide_cut: false,
        front: dodge::Fronts::default(),
        monitors: Vec::new(),
    };
    sh.rebuild();
    sh
}

fn keys(sh: &Shared) -> Vec<String> {
    sh.slots
        .iter()
        .filter_map(Slot::item)
        .map(|i| i.key.clone())
        .collect()
}

#[test]
fn the_items_are_built_once_and_the_drop_of_a_drag_reorders_them_for_every_dock() {
    let mut sh = shared(&["c:\\a.exe", "c:\\b.exe"]);
    let before = keys(&sh);
    assert_eq!(before.len(), 2);
    assert!(!sh.reordered);
    let pin = |p: &str| Pin {
        path: Some(p.into()),
        ..Pin::default()
    };
    sh.set_pins(vec![pin("c:\\b.exe"), pin("c:\\a.exe")]);
    assert!(sh.reordered, "the other docks are told");
    assert_eq!(keys(&sh), [before[1].clone(), before[0].clone()]);
    assert_eq!(
        sh.settings.pinned[0].path.as_deref(),
        Some("c:\\b.exe"),
        "the pins the docks copy are the new order"
    );
}

/// A view without a window that took the items `sh` has, for the pinned apps in `sh` (a fake glass).
fn view_with_items(sh: &Shared) -> View {
    let mut v = View::blank(0, Clock(Rc::new(None)), false, 1, 2);
    v.settings = sh.settings.clone();
    v.geom = Some(geometry(&v.settings, 96, &icons(sh.slots.len()), 2542.0));
    assert!(v.sync_items(sh));
    v
}

#[test]
fn the_start_button_is_the_first_slot_and_the_pinned_part_begins_after_it() {
    let mut off = shared(&["c:\\a.exe", "c:\\b.exe"]);
    let mut on = shared(&["c:\\a.exe", "c:\\b.exe"]);
    on.settings.start_button = true;
    on.rebuild();
    off.rebuild();
    let (v_off, v_on) = (view_with_items(&off), view_with_items(&on));
    assert_eq!(
        (v_off.slots.len(), v_on.slots.len()),
        (2, 3),
        "one item wider"
    );
    assert_eq!(v_on.kinds, icons(3));
    assert!(
        v_on.slots[0].item().unwrap().start
            && v_on.slots[1..].iter().all(|s| !s.item().unwrap().start)
    );
    // The pins are the ones of the settings: the Start button is not among them.
    assert_eq!((v_off.pinned_count(), v_on.pinned_count()), (2, 2));
    assert_eq!(v_on.pinned_keys(), v_off.pinned_keys());
    assert_eq!(v_on.settings.pinned, off.settings.pinned);
    // The strip the pinned icons reorder in starts at the first pinned icon: relative to the glass centre it is half
    // a pitch right of where it was (the dock is centred and one item wider).
    let (s_off, s_on) = (v_off.strip().unwrap(), v_on.strip().unwrap());
    assert_eq!((s_off.count, s_on.count), (2, 2));
    let from_centre =
        |v: &View, s: &Strip| s.first_left - v.geom.unwrap().metrics.window_w as f32 / 2.0;
    let shift = from_centre(&v_on, &s_on) - from_centre(&v_off, &s_off);
    assert!(
        (shift - s_on.pitch / 2.0).abs() < 0.01,
        "{shift} {}",
        s_on.pitch
    );
    // Pressing Start never begins a drag, and the press on a pinned icon is slot 1.
    let mut v = view_with_items(&on);
    v.drag_start(0);
    assert!(v.drag.is_none());
}

#[test]
fn toggling_the_start_button_ends_a_drag_that_counts_slots() {
    let off = shared(&["c:\\a.exe", "c:\\b.exe"]);
    let mut on = shared(&["c:\\a.exe", "c:\\b.exe"]);
    on.settings.start_button = true;
    on.rebuild();
    let mut v = view_with_items(&off);
    let keys = v.pinned_keys();
    v.drag = Some(Drag {
        item: 1,
        to: 1,
        dx: 0.0,
        targets: vec![0.0; 2],
        keys,
    });
    assert!(v.sync_items(&on));
    assert!(v.drag.is_none(), "the same pinned apps, but at other slots");
}

// --- the cover rule on a view without a window (a fake glass) ------------------------------------------------

/// A view that is placed in a strip at the bottom of a 2560x1440 monitor, with the dock in `autohide` mode.
fn placed_view(strip_left: i32) -> View {
    let mut v = View::blank(0, Clock(Rc::new(None)), false, 1, 2);
    v.settings = Dock {
        space: DockSpace::Autohide,
        ..Dock::default()
    };
    v.geom = Some(geometry(&v.settings, 96, &icons(7), 2542.0));
    v.monitor = Rect {
        left: strip_left,
        top: 0,
        right: strip_left + 2560,
        bottom: 1440,
    };
    v.strip = Some(Rect {
        left: strip_left,
        top: 1340,
        right: strip_left + 2560,
        bottom: 1440,
    });
    v
}

fn arm() -> autohide::Out {
    autohide::Out {
        slide: None,
        timer: autohide::Timer::Arm,
    }
}

#[test]
fn the_same_reading_twice_and_a_keep_reading_change_nothing() {
    let mut sh = shared(&[]);
    let w = dodge::Fronts::window(Rect {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
    });
    assert!(sh.take_front(w.clone()), "the first real reading");
    assert!(!sh.take_front(w.clone()), "the same again");
    assert!(
        !sh.take_front(dodge::Fronts::of(dodge::Front::Keep)),
        "Keep says nothing"
    );
    assert_eq!(sh.front, w, "and does not replace what was read");
    assert!(sh.take_front(dodge::Fronts::of(dodge::Front::Clear)));
    assert!(!sh.take_front(dodge::Fronts::of(dodge::Front::Keep)));
    assert_eq!(
        sh.front,
        dodge::Fronts::of(dodge::Front::Clear),
        "a dock switched into the mode now starts from the last real reading"
    );
    // The same foreground with another front window on a monitor is a new reading: the docks judge again.
    let behind = dodge::Behind {
        monitor: Rect {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        },
        frame: Rect {
            left: 0,
            top: 0,
            right: 100,
            bottom: 100,
        },
    };
    assert!(sh.take_front(dodge::Fronts {
        behind: vec![behind],
        ..dodge::Fronts::of(dodge::Front::Clear)
    }));
    // A `Keep` foreground (a menu of ours has the focus) still brings the fronts of the monitors, and keeps the focus.
    let kept = dodge::Fronts {
        behind: vec![behind],
        ..dodge::Fronts::of(dodge::Front::Keep)
    };
    assert!(!sh.take_front(kept), "the same fronts");
    assert!(
        sh.take_front(dodge::Fronts::of(dodge::Front::Keep)),
        "a front window went away"
    );
    assert_eq!(sh.front, dodge::Fronts::of(dodge::Front::Clear));
    // Before the first real reading there is nothing to judge.
    let mut fresh = shared(&[]);
    assert!(!fresh.take_front(dodge::Fronts {
        behind: vec![behind],
        ..dodge::Fronts::of(dodge::Front::Keep)
    }));
}

#[test]
fn a_foreground_window_that_was_closed_under_a_menu_stops_covering_the_dock() {
    let mut sh = shared(&[]);
    let frame = Rect {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
    };
    let w = dodge::Fronts {
        window: 0x77,
        ..dodge::Fronts::window(frame)
    };
    assert!(sh.take_front_with(w.clone(), |_| true));
    // A menu of ours has the focus; the window is still there: nothing changes.
    assert!(!sh.take_front_with(dodge::Fronts::of(dodge::Front::Keep), |h| h == 0x77));
    assert_eq!(sh.front, w);
    // The window was closed (from a dock menu): the stored foreground is dropped and the docks judge again.
    assert!(sh.take_front_with(dodge::Fronts::of(dodge::Front::Keep), |_| false));
    assert_eq!(
        sh.front,
        dodge::Fronts::of(dodge::Front::Clear),
        "no cover, no place, no window to ask about again"
    );
    assert!(
        !sh.take_front_with(dodge::Fronts::of(dodge::Front::Keep), |_| false),
        "dropped once"
    );
    // A reading without a handle (a window that was never asked about) is never dropped.
    let mut other = shared(&[]);
    assert!(other.take_front_with(dodge::Fronts::window(frame), |_| false));
    assert!(!other.take_front_with(dodge::Fronts::of(dodge::Front::Keep), |_| false));
    assert_eq!(other.front, dodge::Fronts::window(frame));
}

#[test]
fn a_dock_switched_into_the_mode_is_covered_until_the_foreground_says_otherwise() {
    let glass = |v: &View| v.rest_glass().unwrap();
    let v = placed_view(0);
    // Nothing read yet (Keep): covered, so it hides after the leave time (the first real reading corrects it).
    let (mut m, fresh) = v.new_machine(&dodge::Fronts::of(dodge::Front::Keep));
    assert!(!fresh);
    assert_eq!(m.settle(), arm());
    // A window over the glass: the same. A desktop or a window that misses the glass: it stays.
    let (mut m, _) = v.new_machine(&dodge::Fronts::window(glass(&v)));
    assert_eq!(m.settle(), arm());
    let (mut m, _) = v.new_machine(&dodge::Fronts::of(dodge::Front::Clear));
    assert_eq!(
        m.settle(),
        autohide::Out {
            slide: None,
            timer: autohide::Timer::Keep
        }
    );
    let g = glass(&v);
    let (mut m, _) = v.new_machine(&dodge::Fronts::window(Rect {
        left: 0,
        top: 0,
        right: 100,
        bottom: g.top,
    }));
    assert_eq!(m.settle().timer, autohide::Timer::Keep);
    // The focus on another monitor, this monitor's own app maximised there: covered all the same.
    let other = dodge::Fronts {
        behind: vec![dodge::Behind {
            monitor: v.monitor,
            frame: v.monitor,
        }],
        ..dodge::Fronts::window(Rect {
            left: -2560,
            top: 0,
            right: 0,
            bottom: 1440,
        })
    };
    let (mut m, _) = v.new_machine(&other);
    assert_eq!(m.settle(), arm());
    // A dock that is not placed yet starts hidden, whatever is in front.
    let mut unplaced = placed_view(0);
    unplaced.strip = None;
    let (m, fresh) = unplaced.new_machine(&dodge::Fronts::of(dodge::Front::Clear));
    assert!(fresh && m.is_hidden());
    // The cursor on the dock holds it open.
    let mut on = placed_view(0);
    on.state.inside = true;
    let (mut m, _) = on.new_machine(&dodge::Fronts::window(glass(&on)));
    assert_eq!(m.settle().timer, autohide::Timer::Keep);
}

#[test]
fn the_cover_is_judged_again_after_the_glass_moved() {
    let mut v = placed_view(0);
    let front = dodge::Fronts::window(Rect {
        left: -2560,
        top: 0,
        right: 0,
        bottom: 1440,
    });
    // The dock is on the monitor at the origin: the window maximised on the monitor left of it misses the glass.
    let (m, _) = v.new_machine(&dodge::Fronts::of(dodge::Front::Clear));
    v.ah = Some(m);
    assert_eq!(
        v.cover_out(&front),
        Some(autohide::Out {
            slide: None,
            timer: autohide::Timer::Keep
        }),
        "still not covered: nothing to do"
    );
    assert!(v.ah.unwrap().is_settled_shown());
    // The dock moves to that monitor (a relayout puts the glass there): the same window now covers it.
    v.monitor = Rect {
        left: -2560,
        top: 0,
        right: 0,
        bottom: 1440,
    };
    v.strip = Some(Rect {
        left: -2560,
        top: 1340,
        right: 0,
        bottom: 1440,
    });
    assert_eq!(v.cover_out(&front), Some(arm()), "the leave time starts");
    // And back: it ends, the leave time is cancelled.
    v.monitor = Rect {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
    };
    v.strip = Some(Rect {
        left: 0,
        top: 1340,
        right: 2560,
        bottom: 1440,
    });
    assert_eq!(
        v.cover_out(&front),
        Some(autohide::Out {
            slide: None,
            timer: autohide::Timer::Cancel
        })
    );
    // A dock that is not placed, or not in the mode, hears nothing.
    v.strip = None;
    assert_eq!(v.cover_out(&front), None);
    let mut off = placed_view(0);
    assert_eq!(off.cover_out(&front), None);
}

#[test]
fn icons_are_asked_for_at_their_largest_drawn_size() {
    let d = Dock::default();
    let g = geometry(&d, 96, &icons(7), 2542.0);
    assert_eq!(icon_request_px(&g), 90); // 56 * 1.6 = 89.6
    let g = geometry(
        &Dock {
            hover_effect: HoverEffect::Grow,
            ..d.clone()
        },
        96,
        &icons(7),
        2542.0,
    );
    assert_eq!(icon_request_px(&g), 61); // 56 * 1.08 = 60.5
    let g = geometry(
        &Dock {
            hover_effect: HoverEffect::None,
            ..d
        },
        96,
        &icons(7),
        2542.0,
    );
    assert_eq!(icon_request_px(&g), 56);
}

#[test]
fn launches_that_succeeded_are_handed_over_once() {
    let _ = take_launched();
    // No window to post to (0): the id is queued, the post is skipped by the failing call.
    // (No identities to cancel either: the registry of failed launches is shared with other tests.)
    launch_done(Some(AppId::from_path("c:\\a.exe").unwrap()), 0, Vec::new())(Ok(()));
    launch_done(Some(AppId::from_path("c:\\b.exe").unwrap()), 0, Vec::new())(Err("no".into()));
    launch_done(None, 0, Vec::new())(Ok(()));
    assert_eq!(
        take_launched(),
        vec![AppId::from_path("c:\\a.exe").unwrap()]
    );
    assert!(take_launched().is_empty());
}

mod bounce;

#[test]
fn the_shared_monitor_list_follows_the_layout_and_is_kept_when_nothing_moved() {
    let desk = |left: i32| crate::monitors::MonitorDesc {
        device: format!("\\\\.\\DISPLAY{left}"),
        handle: 1,
        rect: crate::bar::Rect {
            left,
            top: 0,
            right: left + 1920,
            bottom: 1080,
        },
        dpi: 96,
        refresh_hz: 60,
        primary: left == 0,
    };
    let mut sh = shared(&[]);
    assert!(sh.monitors.is_empty());
    sh.set_monitors(&[desk(0), desk(1920)]);
    assert_eq!(
        sh.monitors.iter().map(|r| r.left).collect::<Vec<_>>(),
        [0, 1920]
    );
    let first = sh.monitors.as_ptr();
    sh.set_monitors(&[desk(0), desk(1920)]);
    assert_eq!(
        sh.monitors.as_ptr(),
        first,
        "the same rectangles: not rebuilt"
    );
    sh.set_monitors(&[desk(0)]);
    assert_eq!(sh.monitors.len(), 1, "a monitor went");
}
