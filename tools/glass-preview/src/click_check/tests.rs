use super::*;

const DOCK: Shape = Shape {
    half_w: 200.0,
    half_h: 80.0,
    radius: 60.0,
};

fn plan_for(stage: i32, shape: &Shape) -> (Plan, Edges) {
    let (gw, gh) = ((shape.half_w * 2.0) as i32, (shape.half_h * 2.0) as i32);
    let window = (100, 50, 100 + gw + 2 * stage, 50 + gh + 2 * stage);
    (Plan::new(window, stage, shape), window)
}

#[test]
fn stage_points_are_off_the_glass_and_the_glass_point_is_on_it() {
    for stage in [48, 139] {
        let (plan, window) = plan_for(stage, &DOCK);
        let (l, t, r, b) = window;
        let (w, h) = ((r - l) as u32, (b - t) as u32);
        // Edge points and the two cut-off corners: all eight survive for a round glass.
        assert_eq!(plan.stage_points.len(), 8, "stage {stage}");
        for &(x, y) in &plan.stage_points {
            assert!(!DOCK.contains_pixel(x - l, y - t, w, h), "({x}, {y})");
            assert!(x >= l && x < r && y >= t && y < b);
        }
        let (gx, gy) = plan.glass_point;
        assert!(DOCK.contains_pixel(gx - l, gy - t, w, h));
        // The glass is big enough that the drag keeps the wheel point on it.
        let moved = (gx - plan.drag_delta.0, gy - plan.drag_delta.1);
        assert!(DOCK.contains_pixel(moved.0 - l, moved.1 - t, w, h));
    }
}

#[test]
fn square_glass_has_no_cut_off_corner_points() {
    let square = Shape {
        radius: 0.0,
        ..DOCK
    };
    let (plan, _) = plan_for(48, &square);
    // The two bounding-box corner points lie on a square glass, so they are dropped.
    assert_eq!(plan.stage_points.len(), 6);
}

#[test]
fn a_report_needs_probes_and_all_of_them_ok() {
    let probe = |ok| Probe {
        what: String::new(),
        ok,
    };
    assert!(!Report { probes: vec![] }.ok());
    assert!(Report {
        probes: vec![probe(true), probe(true)]
    }
    .ok());
    assert!(!Report {
        probes: vec![probe(true), probe(false)]
    }
    .ok());
}
