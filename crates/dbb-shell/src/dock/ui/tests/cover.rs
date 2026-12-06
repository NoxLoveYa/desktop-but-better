use super::*;

// --- the cover rule on a view without a window (a fake glass) ------------------------------------------------

/// A view that is placed in a strip at the bottom of a 2560x1440 monitor, with the dock in `autohide` mode.
pub(super) fn placed_view(strip_left: i32) -> View {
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
