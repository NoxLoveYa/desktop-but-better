use super::*;

#[test]
fn event_names_round_trip() {
    for e in Event::ALL {
        assert_eq!(Event::parse(e.name()), Some(e));
    }
    assert_eq!(Event::parse("snap"), None);
}

#[test]
fn the_bezier_is_monotone_and_hits_its_ends() {
    for c in [
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0, 1.0],
        [0.42, 0.0, 0.58, 1.0],
        [0.33, 0.33, 0.67, 0.67],
    ] {
        assert!(cubic_bezier(c, 0.0).abs() < 1e-4);
        assert!((cubic_bezier(c, 1.0) - 1.0).abs() < 1e-4);
        let mut last = 0.0;
        for i in 0..=200 {
            let v = cubic_bezier(c, i as f32 / 200.0);
            assert!(v >= last - 1e-5, "{c:?} at {i}");
            last = v;
        }
    }
}

#[test]
fn a_curve_holds_from_before_the_delay_and_to_after_the_end() {
    let c = Curve {
        from: 0.9,
        to: 1.0,
        delay_ms: 5.0,
        duration_ms: 200.0,
        bezier: [0.0, 0.0, 0.0, 1.0],
    };
    assert_eq!(c.value_at(-100.0), 0.9);
    assert_eq!(c.value_at(5.0), 0.9);
    assert!((c.value_at(c.end_ms()) - 1.0).abs() < 1e-4);
    assert_eq!(c.value_at(10_000.0), 1.0);
}

#[test]
fn every_stored_curve_is_monotone_and_hits_its_end_values() {
    for e in Event::ALL {
        let ec = curves_for(e);
        assert_eq!(ec.event, e);
        assert!(
            ec.call_to_hook_ms > 0.0 && ec.call_to_hook_ms < 10.0,
            "{e:?}"
        );
        for c in [ec.opacity, ec.scale, ec.morph].into_iter().flatten() {
            assert!(
                c.bezier.iter().all(|v| (0.0..=1.0).contains(v)),
                "{e:?}: control points outside the unit square: {c:?}"
            );
            assert!(c.delay_ms >= 0.0 && c.duration_ms > 0.0, "{e:?}: {c:?}");
            // `from` until the delay, `to` from the end on.
            assert!((c.value_at(-20.0) - c.from).abs() < 1e-6, "{e:?}: {c:?}");
            assert!(
                (c.value_at(c.delay_ms) - c.from).abs() < 1e-4,
                "{e:?}: {c:?}"
            );
            assert!((c.value_at(c.end_ms()) - c.to).abs() < 1e-3, "{e:?}: {c:?}");
            assert!(
                (c.value_at(c.end_ms() + 1000.0) - c.to).abs() < 1e-6,
                "{e:?}: {c:?}"
            );
            // Monotone, and never outside `from` and `to`.
            let direction = (c.to - c.from).signum();
            let (lo, hi) = (c.from.min(c.to) - 1e-4, c.from.max(c.to) + 1e-4);
            let mut last = c.from;
            for i in 0..=500 {
                let v = c.value_at(c.end_ms() * i as f32 / 500.0);
                assert!(
                    (v - last) * direction >= -1e-5,
                    "{e:?}: {c:?} is not monotone at step {i}"
                );
                assert!(
                    (lo..=hi).contains(&v),
                    "{e:?}: {c:?} leaves its range at step {i}: {v}"
                );
                last = v;
            }
        }
    }
}

#[test]
fn the_morph_tables_run_from_0_to_1_and_never_back() {
    for e in [Event::Maximize, Event::RestoreDown] {
        let c = curves_for(e);
        let table = c.morph_table.expect("a table");
        assert_eq!(table.first().map(|p| p.1), Some(0.0), "{e:?}");
        assert_eq!(table.last().map(|p| p.1), Some(1.0), "{e:?}");
        assert!(
            table
                .windows(2)
                .all(|w| w[1].0 > w[0].0 && w[1].1 >= w[0].1),
            "{e:?}: not monotone"
        );
        // The table is what the morph follows, and its end is the end of the animation.
        assert_eq!(c.morph_end_ms(), table.last().map(|p| p.0));
        let steep = table
            .windows(2)
            .map(|w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0))
            .fold(0.0f32, f32::max);
        // The knee: about 7 % of the travel per ms at 130 ms (README, "LB2b-2 results").
        assert!(steep > 0.02 && steep < 0.1, "{e:?}: {steep}");
        // Half way at about 130 ms, almost nothing before 90 ms.
        assert!(
            (c.morph_progress(130.0).unwrap() - 0.5).abs() < 0.1,
            "{e:?}"
        );
        assert!(c.morph_progress(90.0).unwrap() < 0.1, "{e:?}");
    }
    // An event without a table uses its Bezier or has no morph.
    assert!(curves_for(Event::Open).morph_progress(10.0).is_none());
    assert_eq!(table_value(&[(10.0, 0.0), (20.0, 1.0)], 15.0), 0.5);
    assert_eq!(table_value(&[(10.0, 0.0), (20.0, 1.0)], 5.0), 0.0);
    assert_eq!(table_value(&[(10.0, 0.0), (20.0, 1.0)], 25.0), 1.0);
    assert_eq!(table_value(&[], 1.0), 0.0);
}

#[test]
fn only_restore_waits_for_its_window_to_appear() {
    for e in Event::ALL {
        assert_eq!(
            curves_for(e).appears_ms.is_some(),
            e == Event::Restore,
            "{e:?}"
        );
    }
}

#[test]
fn the_stored_events_match_what_was_measured_of_them() {
    // Which signal each event has (the matrix of the README).
    for e in [Event::Open, Event::Hide, Event::Close] {
        let ec = curves_for(e);
        assert!(
            ec.opacity.is_some() && ec.scale.is_some() && ec.morph.is_none(),
            "{e:?}"
        );
        assert!(matches!(ec.anchor, Anchor::WindowCentre { .. }), "{e:?}");
    }
    for e in [Event::Minimize, Event::Restore] {
        let ec = curves_for(e);
        assert!(
            ec.opacity.is_none() && ec.scale.is_some() && ec.anchor == Anchor::TaskbarButton,
            "{e:?}"
        );
    }
    for e in [Event::Maximize, Event::RestoreDown] {
        let ec = curves_for(e);
        assert!(
            ec.morph.is_some() && ec.scale.is_none() && ec.anchor == Anchor::None,
            "{e:?}"
        );
    }
    let reshow = curves_for(Event::Reshow);
    assert!(reshow.opacity.is_none() && reshow.scale.is_none() && reshow.morph.is_none());
    // The shapes: open fades in well before it has finished growing; hide and close shrink and
    // fade together; the closed window's thumbnail outlives the fade; a minimised window
    // vanishes when its scale ends.
    let open = curves_for(Event::Open);
    assert!(open.opacity.unwrap().end_ms() < open.scale.unwrap().end_ms() / 2.0);
    assert!(open.scale.unwrap().from < 0.9 && open.scale.unwrap().to == 1.0);
    let close = curves_for(Event::Close);
    assert!(close.thumbnail_blank_ms.unwrap() > close.opacity.unwrap().end_ms());
    assert!(curves_for(Event::Hide).thumbnail_blank_ms.is_none());
    let minimize = curves_for(Event::Minimize);
    assert!(minimize.vanishes_ms.unwrap() >= minimize.scale.unwrap().end_ms() - 5.0);
}
