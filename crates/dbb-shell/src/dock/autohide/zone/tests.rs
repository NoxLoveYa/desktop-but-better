use super::*;

fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
    Rect {
        left: l,
        top: t,
        right: rr,
        bottom: b,
    }
}

const MONITOR: Rect = Rect {
    left: -2560,
    top: 0,
    right: 0,
    bottom: 1440,
};

/// A 400 px wide, 80 px tall glass, centred on the monitor and 6 px above its bottom edge, in a 480 px wide room.
fn place(dpi: u32, zone_px: u32) -> Place {
    Place {
        glass: r(-1480, 1354, -1080, 1434),
        widest: 480,
        monitor: MONITOR,
        dpi,
        zone_px,
    }
}

#[test]
fn the_band_is_the_setting_tall_and_reaches_a_margin_past_the_glass() {
    let z = zone(&place(96, 8), false);
    assert_eq!(z.bounds, r(-1496, 1432, -1064, 1440));
    assert_eq!(z.cutout, None, "not settled: the band is whole");
}

#[test]
fn the_band_scales_with_the_monitors_dpi_not_the_docks() {
    // 150 %: 8 px -> 12, 16 px -> 24.
    assert_eq!(
        zone(&place(144, 8), false).bounds,
        r(-1504, 1428, -1056, 1440)
    );
    assert_eq!(
        zone(&place(192, 8), false).bounds,
        r(-1512, 1424, -1048, 1440)
    );
}

#[test]
fn the_setting_sets_the_height_and_a_zero_still_leaves_one_row() {
    for (px, rows) in [(1, 1), (8, 8), (20, 20), (40, 40), (0, 1)] {
        let b = zone(&place(96, px), false).bounds;
        assert_eq!((b.height(), b.bottom), (rows, 1440), "{px}");
    }
}

#[test]
fn the_band_stays_on_the_monitor() {
    // A glass that reaches both sides of the monitor: the band is clamped to it.
    let wide = Place {
        glass: r(-2560, 1354, 0, 1434),
        widest: 2560,
        ..place(96, 8)
    };
    assert_eq!(zone(&wide, false).bounds, r(-2560, 1432, 0, 1440));
    // A band taller than the monitor is the monitor.
    let tiny = Place {
        monitor: r(-100, 1420, 0, 1440),
        ..place(96, 40)
    };
    assert_eq!(zone(&tiny, false).bounds.top, 1420);
}

#[test]
fn it_follows_the_dock_to_another_monitor_and_another_width() {
    let on_other = Place {
        glass: r(300, 1354, 600, 1434),
        monitor: r(0, 0, 2560, 1440),
        ..place(96, 8)
    };
    assert_eq!(zone(&on_other, false).bounds, r(284, 1432, 616, 1440));
}

#[test]
fn a_settled_dock_takes_the_rows_of_its_widest_glass_back() {
    // 8 rows from 1432; the glass ends at 1434: two glass rows are in the band. The widest glass (480) is wider than the
    // band (432), so the hole is the band's width.
    let z = zone(&place(96, 8), true);
    assert_eq!(z.bounds, r(-1496, 1432, -1064, 1440));
    assert_eq!(z.cutout, Some(r(-1496, 1432, -1064, 1434)));
    // A widest glass narrower than the band leaves the margins its columns.
    let narrow = Place {
        widest: 400,
        ..place(96, 8)
    };
    assert_eq!(
        zone(&narrow, true).cutout,
        Some(r(-1480, 1432, -1080, 1434))
    );
}

#[test]
fn the_hole_never_reaches_the_gap_under_the_glass_or_the_margins() {
    let z = zone(&place(96, 40), true);
    let hole = z.cutout.expect("a 40 px band reaches into the glass");
    // Under the glass (rows 1434..1440) the band stays: the cursor there is still "on the dock".
    assert_eq!(hole.bottom, 1434);
    assert!(hole.bottom < z.bounds.bottom);
    // Beside the widest glass the margin stays only when the band reaches past it; the hole is inside the band.
    assert!(hole.left >= z.bounds.left && hole.right <= z.bounds.right);
    assert!(hole.top >= z.bounds.top);
}

#[test]
fn a_band_that_stays_in_the_gap_has_nothing_to_give_back() {
    // 6 px band = the gap: nothing of the glass is under it.
    assert_eq!(zone(&place(96, 6), true).cutout, None);
    assert_eq!(zone(&place(96, 1), true).cutout, None);
}

#[test]
fn a_dock_resting_on_the_edge_gives_back_all_its_columns() {
    let flush = Place {
        glass: r(-1480, 1360, -1080, 1440),
        ..place(96, 8)
    };
    let z = zone(&flush, true);
    assert_eq!(z.cutout, Some(r(-1496, 1432, -1064, 1440)));
}
