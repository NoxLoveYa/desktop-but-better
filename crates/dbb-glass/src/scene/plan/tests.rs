use super::*;
use crate::geom::intersect;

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
#[test]
fn footprint_blur_grows_by_pad_plus_two() {
    // `glass_params` has no shadow, so the draw rect below is the 4 px margin one.
    let params = glass_params(2.0);
    let draw = params.draw_rect([300, 200]);
    assert_eq!(draw, rect(246, 176, 108, 48));
    // sigma 2: kernel radius 6, so pad 6 and 8 px of growth.
    assert_eq!(footprint(draw, &params, CANVAS), rect(238, 168, 124, 64));

    // Half-res: the kernel is for sigma 1 in decimated px (radius 4), so pad 4 * 2 = 8.
    let half = GlassParams {
        blur_decimation: 2,
        ..glass_params(2.0)
    };
    assert_eq!(footprint(draw, &half, CANVAS), rect(236, 166, 128, 68));
    // Quarter-res: sigma 0.5 (radius 2), pad 2 * 4 = 8.
    let quarter = GlassParams {
        blur_decimation: 4,
        ..glass_params(2.0)
    };
    assert_eq!(footprint(draw, &quarter, CANVAS), rect(236, 166, 128, 68));
    // sigma 1: 3 -> 2 pairs -> radius 4 -> grow 6.
    let s = glass_params(1.0);
    assert_eq!(footprint(draw, &s, CANVAS), rect(240, 170, 120, 60));
    // sigma 3: 9 -> 5 pairs -> radius 10 -> grow 12.
    let s3 = glass_params(3.0);
    assert_eq!(footprint(draw, &s3, CANVAS), rect(234, 164, 132, 72));
}

#[test]
fn footprint_is_clamped_to_the_canvas() {
    let params = glass_params(2.0);
    // Draw rect touching the top-left corner.
    let draw = params.draw_rect([54, 24]);
    assert_eq!(draw, rect(0, 0, 108, 48));
    assert_eq!(footprint(draw, &params, CANVAS), rect(0, 0, 116, 56));
    // Draw rect touching the bottom-right corner.
    let draw = params.draw_rect([640 - 54, 360 - 24]);
    assert_eq!(draw, rect(532, 312, 108, 48));
    assert_eq!(footprint(draw, &params, CANVAS), rect(524, 304, 116, 56));
}

#[test]
fn footprint_without_blur_is_the_draw_rect_plus_two() {
    // The lens looks inward, so even a strong dispersion does not widen the footprint.
    let params = GlassParams {
        blur_scale: 0.0,
        dispersion: 0.05,
        shadow_opacity: 0.0,
        ..GlassParams::default()
    };
    let draw = params.draw_rect([300, 200]);
    assert_eq!(draw, rect(96, 116, 408, 168));
    assert_eq!(footprint(draw, &params, CANVAS), rect(94, 114, 412, 172));

    // With the default shadow the draw rect carries the margin 18; the footprint follows.
    let params = GlassParams {
        blur_scale: 0.0,
        ..GlassParams::default()
    };
    let draw = params.draw_rect([300, 200]);
    assert_eq!(draw, rect(82, 102, 436, 196));
    assert_eq!(footprint(draw, &params, CANVAS), rect(80, 100, 440, 200));
}

#[test]
fn overlay_glass_reads_nothing_and_is_never_dependent() {
    let params = GlassParams {
        overlay: true,
        ..GlassParams::default()
    };
    let draw = params.draw_rect([300, 200]);
    // No blur chain either, whatever Appearance says.
    assert!(!params.resolve().blurs());
    assert_eq!(footprint(draw, &params, CANVAS).w, 0);
    let overlay = |n: u32, z: i32| {
        let bounds = params.draw_rect([300, 200]);
        PlanItem {
            id: id(n),
            z,
            seq: u64::from(n),
            bounds,
            glass: Some(GlassGeom {
                footprint: footprint(bounds, &params, CANVAS),
                blurred: params.resolve().blurs(),
                reads_backdrop: false,
            }),
        }
    };
    // A quad right under it: a blurred glass would depend on it, the overlay does not.
    let items = [quad(1, -1, rect(280, 180, 40, 40)), overlay(2, 0)];
    for mode in [PlanMode::Composite, layer(true)] {
        let p = plan(CANVAS, mode, &items);
        assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Backdrop);
        assert_eq!(p.work_region, None);
        assert_eq!(p.pass_count(), 1);
    }
}

#[test]
fn a_glass_that_reads_the_backdrop_is_never_dependent() {
    // A glass under it (z 0) overlaps its footprint: dependent, unless it asks for the plain backdrop.
    let mut above = g(2, 1);
    let items = [g(1, 0), above.clone()];
    for mode in [PlanMode::Composite, layer(true)] {
        assert_eq!(
            plan(CANVAS, mode, &items).glass_plan(id(2)).unwrap().source,
            Source::Composite
        );
    }
    above.glass.as_mut().unwrap().reads_backdrop = true;
    let items = [g(1, 0), above];
    for mode in [PlanMode::Composite, layer(true)] {
        let p = plan(CANVAS, mode, &items);
        assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Backdrop);
        assert_eq!(p.work_region, None);
        let clear = matches!(mode, PlanMode::Layer { .. });
        // Both blurs first, then one pass; the glass above still blends over the one below.
        assert_eq!(p.steps, vec![blur(1), blur(2), target(clear, &[1, 2])]);
        assert!(!p.glass_plan(id(2)).unwrap().write_target);
    }
}

#[test]
fn footprint_pad_follows_the_resolved_blur() {
    // Default appearance: sigma 3 on a 400x160 glass, full resolution: kernel radius 10,
    // pad 10, footprint grows by 12.
    let params = GlassParams::default();
    let draw = params.draw_rect([300, 200]);
    assert_eq!(footprint(draw, &params, CANVAS), rect(70, 90, 460, 220));
    // Half resolution (pinned): kernel for sigma 1.5 (radius 6 decimated px), pad 12,
    // footprint grows by 14.
    let half = GlassParams {
        blur_decimation: 2,
        ..GlassParams::default()
    };
    assert_eq!(footprint(draw, &half, CANVAS), rect(68, 88, 464, 224));
    // Ultra-clear: sigma 1.5, full resolution: radius 6, pad 6, grows by 8.
    let clear = GlassParams {
        appearance: 0.0,
        ..GlassParams::default()
    };
    assert_eq!(footprint(draw, &clear, CANVAS), rect(74, 94, 452, 212));
}

#[test]
fn footprint_covers_the_full_blur_reach_at_the_tinted_end() {
    // Fully tinted: sigma 40 at eighth resolution is a kernel for sigma 5 (radius 16
    // decimated px), so pad 128 px; the draw rect (436x196) is 4 modulo 8 on both sides, so
    // the chain's region is rounded up by 4: reach 128 + 4 + 1 = 133, and the footprint
    // grows by 134 (not the 30 + 2 that a chain capped at sigma 10 gave).
    let tinted = GlassParams {
        appearance: 1.0,
        ..GlassParams::default()
    };
    let r = tinted.resolve();
    assert_eq!((r.chain_sigma_px(), r.decimation), (40.0, 8));
    assert_eq!(r.blur_reach_px(), 133);
    let canvas = [1000, 800];
    let draw = tinted.draw_rect([500, 400]);
    assert_eq!(draw, rect(282, 302, 436, 196));
    let fp = footprint(draw, &tinted, canvas);
    assert_eq!(fp, rect(148, 168, 704, 464));
    // The footprint holds everything the chain reads: reach beyond the draw rect + 1.
    assert_eq!(
        fp,
        grow(draw, r.blur_reach_px() + 1),
        "footprint = draw rect + reach + 1 px of safety"
    );
    let reads = crate::blur::source_reads(draw, r.chain_sigma_px(), r.decimation);
    assert_eq!(
        intersect(reads, fp),
        Some(reads),
        "the chain reads inside it"
    );
    // A pinned decimation too low for the sigma is clamped to the cap, and the footprint
    // follows the clamped sigma (10 at decimation 1: radius 30).
    let clamped = GlassParams {
        blur_decimation: 1,
        ..tinted
    };
    assert_eq!(clamped.resolve().chain_sigma_px(), 10.0);
    assert_eq!(footprint(draw, &clamped, canvas), rect(250, 270, 500, 260));
}

#[test]
fn footprint_holds_what_the_chain_reads_for_every_decimation_and_size() {
    // Odd glass sizes make the draw rect round up unevenly at every decimation; the
    // footprint (unclamped, on a big canvas) must still hold the chain's reads.
    let big = [4000, 4000];
    for decimation in [1u32, 2, 4, 8] {
        for extra in 0..8 {
            let params = GlassParams {
                size_px: [100.0 + extra as f32, 40.0 + extra as f32],
                shadow_opacity: 0.0,
                ..GlassParams::default()
            }
            .with_blur(2.0 * decimation as f32, decimation);
            let r = params.resolve();
            let draw = params.draw_rect([2000, 2000]);
            let fp = footprint(draw, &params, big);
            let reads = crate::blur::source_reads(draw, r.chain_sigma_px(), r.decimation);
            assert_eq!(
                intersect(reads, fp),
                Some(reads),
                "decimation {decimation} extra {extra}: {reads:?} not in {fp:?}"
            );
        }
    }
}
