use super::*;
use crate::geom::intersect;

mod footprint;

const CANVAS: [u32; 2] = [640, 360];

fn rect(x: i32, y: i32, w: u32, h: u32) -> Rect {
    Rect { x, y, w, h }
}

fn id(n: u32) -> ItemId {
    ItemId(n)
}

fn layer(clear_transparent: bool) -> PlanMode {
    PlanMode::Layer { clear_transparent }
}

/// Glass of 100x40 px around `centre`, blur pinned to `sigma` (0 = off). The shadow is
/// off, so the margin is `margin_px` (draw rect 108x48) and the numbers stay small.
fn glass_params(sigma: f32) -> GlassParams {
    GlassParams {
        size_px: [100.0, 40.0],
        shadow_opacity: 0.0,
        ..GlassParams::default()
    }
    .with_blur(sigma, 0)
}

fn glass(n: u32, z: i32, centre: [i32; 2], sigma: f32) -> PlanItem {
    let params = glass_params(sigma);
    let bounds = params.draw_rect(centre);
    PlanItem {
        id: id(n),
        z,
        seq: u64::from(n),
        bounds,
        glass: Some(GlassGeom {
            footprint: footprint(bounds, &params, CANVAS),
            blurred: sigma > 0.0,
            reads_backdrop: false,
        }),
    }
}

fn quad(n: u32, z: i32, bounds: Rect) -> PlanItem {
    PlanItem {
        id: id(n),
        z,
        seq: u64::from(n),
        bounds,
        glass: None,
    }
}

/// Glass at (200, 100) of draw rect (146, 76, 108, 48); sigma 2 footprint (138, 68, 124, 64).
fn g(n: u32, z: i32) -> PlanItem {
    glass(n, z, [200, 100], 2.0)
}

fn target(clear: bool, draws: &[u32]) -> Step {
    Step::TargetPass {
        clear,
        draws: draws.iter().map(|&n| id(n)).collect(),
    }
}

fn work(blit: bool, draws: &[u32]) -> Step {
    Step::WorkPass {
        blit,
        draws: draws.iter().map(|&n| id(n)).collect(),
    }
}

fn blur(n: u32) -> Step {
    Step::Blur { glass: id(n) }
}

fn snapshot(n: u32) -> Step {
    Step::Snapshot { glass: id(n) }
}

// 1
#[test]
fn empty_scene() {
    let p = plan(CANVAS, PlanMode::Composite, &[]);
    assert!(p.steps.is_empty());
    assert!(p.glass.is_empty());
    assert_eq!(p.work_region, None);

    for clear_transparent in [true, false] {
        let p = plan(CANVAS, layer(clear_transparent), &[]);
        assert_eq!(p.steps, vec![target(true, &[])]);
        assert_eq!(p.work_region, None);
    }
}

// 2
#[test]
fn one_blurred_glass() {
    let items = [g(1, 0)];
    let p = plan(CANVAS, PlanMode::Composite, &items);
    assert_eq!(p.steps, vec![blur(1), target(false, &[1])]);
    let gp = p.glass_plan(id(1)).unwrap();
    assert_eq!(gp.source, Source::Backdrop);
    assert!(!gp.write_target);
    assert!(!gp.to_work);

    let p = plan(CANVAS, layer(true), &items);
    assert_eq!(p.steps, vec![blur(1), target(true, &[1])]);
    let gp = p.glass_plan(id(1)).unwrap();
    assert_eq!(gp.source, Source::Backdrop);
    assert!(gp.write_target);

    let p = plan(CANVAS, layer(false), &items);
    assert!(!p.glass_plan(id(1)).unwrap().write_target);
    assert_eq!(p.pass_count(), 3);
}

// 3
#[test]
fn quad_above_glass_is_independent() {
    let items = [g(1, 0), quad(2, 10, rect(160, 90, 40, 20))];
    for mode in [PlanMode::Composite, layer(true)] {
        let p = plan(CANVAS, mode, &items);
        assert_eq!(p.glass_plan(id(1)).unwrap().source, Source::Backdrop);
        assert_eq!(p.work_region, None);
        let clear = matches!(mode, PlanMode::Layer { .. });
        assert_eq!(p.steps, vec![blur(1), target(clear, &[1, 2])]);
    }
}

// 4
#[test]
fn quad_below_makes_glass_dependent() {
    let items = [quad(1, -1, rect(160, 90, 40, 20)), g(2, 0)];
    let fp = items[1].glass.unwrap().footprint;
    assert_eq!(fp, rect(138, 68, 124, 64));

    let p = plan(CANVAS, layer(true), &items);
    assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Composite);
    assert_eq!(p.work_region, Some(fp));
    assert_eq!(
        p.steps,
        vec![work(true, &[1]), blur(2), target(true, &[1, 2])]
    );
    // The quad lies under the draw rect, so the glass must blend.
    assert!(!p.glass_plan(id(2)).unwrap().write_target);

    let p = plan(CANVAS, PlanMode::Composite, &items);
    assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Composite);
    assert_eq!(p.work_region, None);
    assert_eq!(
        p.steps,
        vec![target(false, &[1]), blur(2), target(false, &[2])]
    );
}

// 5
#[test]
fn footprint_edge_touch_versus_overlap() {
    // Footprint is (138, 68, 124, 64): x 138..262, y 68..132.
    let touching = [quad(1, -1, rect(38, 90, 100, 20)), g(2, 0)];
    let overlapping = [quad(1, -1, rect(38, 90, 101, 20)), g(2, 0)];
    let below = [quad(1, -1, rect(160, 4, 40, 64)), g(2, 0)];
    let below_by_one = [quad(1, -1, rect(160, 4, 40, 65)), g(2, 0)];
    for mode in [PlanMode::Composite, layer(true)] {
        for items in [&touching, &below] {
            let p = plan(CANVAS, mode, items);
            assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Backdrop);
        }
        for items in [&overlapping, &below_by_one] {
            let p = plan(CANVAS, mode, items);
            assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Composite);
        }
    }
    // Zero-area bounds never overlap.
    let empty = [quad(1, -1, rect(160, 90, 0, 20)), g(2, 0)];
    let p = plan(CANVAS, PlanMode::Composite, &empty);
    assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Backdrop);
}

// 6
#[test]
fn glass_over_glass() {
    let items = [g(1, 0), glass(2, 1, [240, 110], 2.0)];
    let p = plan(CANVAS, layer(true), &items);
    assert_eq!(p.glass_plan(id(1)).unwrap().source, Source::Backdrop);
    assert!(p.glass_plan(id(1)).unwrap().to_work);
    assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Composite);
    assert!(!p.glass_plan(id(2)).unwrap().to_work);
    assert_eq!(
        p.steps,
        vec![blur(1), work(true, &[1]), blur(2), target(true, &[1, 2])]
    );
    // The lower glass has nothing below, the upper one does.
    assert!(p.glass_plan(id(1)).unwrap().write_target);
    assert!(!p.glass_plan(id(2)).unwrap().write_target);

    let p = plan(CANVAS, PlanMode::Composite, &items);
    assert_eq!(
        p.steps,
        vec![blur(1), target(false, &[1]), blur(2), target(false, &[2])]
    );
}

// 7
#[test]
fn ties_follow_insertion_order() {
    // Same z, inserted: quad (seq 1), glass (seq 2), quad (seq 3).
    let mut items = vec![
        quad(3, 5, rect(160, 90, 40, 20)),
        PlanItem { seq: 2, ..g(2, 5) },
        PlanItem {
            seq: 1,
            ..quad(1, 5, rect(160, 90, 40, 20))
        },
    ];
    sort_items(&mut items);
    let order: Vec<u32> = items.iter().map(|i| i.id.0).collect();
    assert_eq!(order, vec![1, 2, 3]);
    let p = plan(CANVAS, PlanMode::Composite, &items);
    // The quad inserted before is below the glass, the one inserted after is above.
    assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Composite);
    assert_eq!(
        p.steps,
        vec![target(false, &[1]), blur(2), target(false, &[2, 3])]
    );

    // `set_z` changes z only and keeps seq: the glass moves above both quads.
    for item in &mut items {
        if item.id == id(2) {
            item.z = 9;
        }
    }
    sort_items(&mut items);
    let order: Vec<u32> = items.iter().map(|i| i.id.0).collect();
    assert_eq!(order, vec![1, 3, 2]);
    assert_eq!(items[2].seq, 2);

    // And below both with a lower z.
    items[2].z = 1;
    sort_items(&mut items);
    let order: Vec<u32> = items.iter().map(|i| i.id.0).collect();
    assert_eq!(order, vec![2, 1, 3]);
    let p = plan(CANVAS, PlanMode::Composite, &items);
    assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Backdrop);
}

// 8
#[test]
fn unblurred_dependent_glass_snapshots() {
    let below = quad(1, -1, rect(160, 90, 40, 20));
    let unblurred = glass(2, 0, [200, 100], 0.0);
    assert!(!unblurred.glass.unwrap().blurred);
    let items = [below, unblurred];

    let p = plan(CANVAS, PlanMode::Composite, &items);
    assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Snapshot);
    assert_eq!(
        p.steps,
        vec![target(false, &[1]), snapshot(2), target(false, &[2])]
    );

    let p = plan(CANVAS, layer(true), &items);
    assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Snapshot);
    assert_eq!(
        p.steps,
        vec![work(true, &[1]), snapshot(2), target(true, &[1, 2])]
    );
    assert_eq!(p.pass_count(), 2);

    // An unblurred independent glass has no step but its draw.
    let p = plan(CANVAS, PlanMode::Composite, &[items[1].clone()]);
    assert_eq!(p.steps, vec![target(false, &[2])]);
}

// 9
#[test]
fn work_passes_only_hold_items_that_matter() {
    // Dependent glass 3 (footprint x 138..262, y 68..132). Quad 1 is under it, quad 2 is far
    // away, quad 4 comes after the glass.
    let items = [
        quad(1, -2, rect(160, 90, 40, 20)),
        quad(2, -1, rect(500, 300, 40, 20)),
        g(3, 0),
        quad(4, 1, rect(160, 90, 40, 20)),
    ];
    let p = plan(CANVAS, layer(true), &items);
    assert_eq!(p.work_region, Some(rect(138, 68, 124, 64)));
    assert_eq!(
        p.steps,
        vec![work(true, &[1]), blur(3), target(true, &[1, 2, 3, 4])]
    );
    assert!(p.glass_plan(id(3)).unwrap().source == Source::Composite);
    assert!(!p.glass_plan(id(3)).unwrap().to_work);
}

#[test]
fn work_region_unions_and_splits_runs() {
    // Dock-like scene: icons under the panel, a label, then a button over the panel's right
    // end. Panel and button are both dependent.
    let panel = glass(5, 0, [200, 100], 2.0);
    let button = glass(7, 20, [250, 100], 2.0);
    let items = [
        quad(1, -10, rect(150, 90, 20, 20)),
        quad(2, -10, rect(180, 90, 20, 20)),
        panel,
        quad(6, 10, rect(150, 110, 100, 10)),
        button,
        quad(8, 30, rect(150, 90, 20, 20)),
    ];
    let p = plan(CANVAS, layer(true), &items);
    let fp_panel = items[2].glass.unwrap().footprint;
    let fp_button = items[4].glass.unwrap().footprint;
    assert_eq!(p.work_region, Some(union(fp_panel, fp_button)));
    assert_eq!(
        p.steps,
        vec![
            work(true, &[1, 2]),
            blur(5),
            work(false, &[5, 6]),
            blur(7),
            target(true, &[1, 2, 5, 6, 7, 8]),
        ]
    );
    assert!(p.glass_plan(id(5)).unwrap().to_work);
    assert!(!p.glass_plan(id(7)).unwrap().to_work);
    assert_eq!(p.pass_count(), 7);

    let p = plan(CANVAS, PlanMode::Composite, &items);
    assert_eq!(
        p.steps,
        vec![
            target(false, &[1, 2]),
            blur(5),
            target(false, &[5, 6]),
            blur(7),
            target(false, &[7, 8]),
        ]
    );
    assert_eq!(p.pass_count(), 7);
}

#[test]
fn independent_blurs_go_first() {
    // Glass 2 is independent, glass 4 depends on quad 3, which lies in its footprint only.
    let items = [
        quad(1, -1, rect(400, 250, 30, 30)),
        glass(2, 0, [100, 50], 2.0),
        glass(4, 1, [420, 265], 2.0),
    ];
    let p = plan(CANVAS, PlanMode::Composite, &items);
    assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Backdrop);
    assert_eq!(p.glass_plan(id(4)).unwrap().source, Source::Composite);
    assert_eq!(
        p.steps,
        vec![
            blur(2),
            target(false, &[1, 2]),
            blur(4),
            target(false, &[4])
        ]
    );
}

// 10

// The scene skips a re-plan when a quad drawn after every glass moves (`quad_change_replans`):
// that is only right if nothing in the plan reads such an item's bounds.
#[test]
fn bounds_of_an_item_after_every_glass_never_reach_the_plan() {
    let far = rect(500, 300, 20, 20);
    let bounds = [
        far,
        rect(0, 0, 640, 360),
        rect(146, 76, 108, 48),
        rect(130, 60, 140, 80),
        rect(137, 67, 1, 1),
        rect(262, 100, 30, 30),
        rect(150, 90, 0, 0),
    ];
    // Glass in every shape: independent, dependent with and without blur, side by side.
    let glass_sets: [Vec<PlanItem>; 4] = [
        vec![g(1, 0)],
        vec![g(1, 0), glass(2, 1, [230, 110], 2.0)],
        vec![
            quad(1, -1, rect(140, 70, 20, 20)),
            g(2, 0),
            glass(3, 1, [220, 100], 0.0),
        ],
        vec![g(1, 0), glass(2, 0, [420, 265], 2.0), g(3, 4)],
    ];
    for glass_set in &glass_sets {
        let last_z = glass_set.iter().map(|item| item.z).max().unwrap();
        let last_seq = glass_set.iter().map(|item| item.seq).max().unwrap();
        for mode in [PlanMode::Composite, layer(true), layer(false)] {
            let plan_of = |bounds: Rect| {
                let mut items = glass_set.clone();
                // After every glass: a higher z, or the same z inserted later.
                for (z, seq) in [(last_z + 1, 100), (last_z, last_seq + 1)] {
                    items.push(PlanItem {
                        id: id(99),
                        z,
                        seq,
                        bounds,
                        glass: None,
                    });
                    sort_items(&mut items);
                }
                plan(CANVAS, mode, &items)
            };
            let reference = plan_of(far);
            for b in bounds {
                assert_eq!(plan_of(b), reference, "{mode:?} {b:?}");
            }
        }
    }

    // The same item drawn before a glass does reach it.
    let mut under = vec![quad(9, -1, far), g(1, 0)];
    let away = plan(CANVAS, PlanMode::Composite, &under);
    under[0].bounds = rect(150, 90, 20, 20);
    assert_ne!(plan(CANVAS, PlanMode::Composite, &under), away);
}
