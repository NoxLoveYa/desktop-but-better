//! Moving and resizing glass (M2 R0): a blurred glass that moves, or resizes within its
//! reserve, rewrites uniforms only: no texture, buffer or bind group is created, and the
//! picture is the one a fresh scene draws at the new place.

use dbb_glass::{GlassItem, ItemId, ItemKind, Quad, Scene};

use super::support::*;

/// Composite of one glass item in a fresh scene.
fn fresh(ctx: &Ctx, item: &GlassItem) -> Vec<u8> {
    ctx.composite_of(&[(0, item.clone())])
}

/// `item` at another size with the blur pinned to the same sigma and decimation: the resolved
/// sigma follows the glass size, and a different sigma is a different chain (rebuilt, not
/// retargeted), so an animation that resizes pins it.
fn resized(mut item: GlassItem, size: [f32; 2]) -> GlassItem {
    let decimation = item.params.resolve().decimation;
    item.params.size_px = size;
    item.params = item.params.with_blur(2.0, decimation);
    item
}

#[test]
fn a_move_of_a_blurred_glass_allocates_nothing_and_draws_like_a_fresh_scene() {
    let ctx = Ctx::new();
    // Full and half resolution blur, so the three-pass chain is covered.
    for half_res in [false, true] {
        let first = glass([320, 180], 2.0, half_res);
        let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
        let id = scene.insert(0, ItemKind::Glass(first.clone()));
        ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
        assert!(
            scene.stats().gpu_objects_created > 0,
            "the first prepare builds the chain"
        );

        // Several moves, in both axes and by one pixel, across the same scene.
        for centre in [[300, 170], [301, 170], [301, 171], [340, 200], [320, 180]] {
            let moved = GlassItem {
                centre,
                ..first.clone()
            };
            scene.set_glass(id, &moved);
            let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
            let stats = scene.stats();
            assert!(stats.replanned, "{centre:?}");
            assert_eq!(
                (
                    stats.textures_created,
                    stats.gpu_objects_created,
                    stats.blur_retargeted
                ),
                (0, 0, 1),
                "half_res {half_res} {centre:?}: a move allocates nothing"
            );
            assert_eq!(
                differing(&out, &fresh(&ctx, &moved)),
                0,
                "half_res {half_res} {centre:?}: a moved glass differs from a fresh one"
            );
        }
    }
    ctx.no_errors();
}

#[test]
fn a_resize_within_the_reserve_allocates_nothing() {
    let ctx = Ctx::new();
    for half_res in [false, true] {
        let small = glass([320, 180], 2.0, half_res);
        let big = resized(small.clone(), [260.0, 140.0]);
        let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
        let id = scene.insert(0, ItemKind::Glass(small.clone()));
        let rect = big.draw_rect();
        scene.reserve_glass(id, [rect.w, rect.h]);
        ctx.draw_composite(&mut scene, &ctx.backdrop, &target);

        // A magnification-like sequence: grow, move while grown, shrink.
        for (centre, size) in [
            ([320, 180], [230.0, 120.0]),
            ([330, 185], [260.0, 140.0]),
            ([340, 190], [215.0, 111.0]),
            ([320, 180], [200.0, 100.0]),
        ] {
            let next = resized(
                GlassItem {
                    centre,
                    ..small.clone()
                },
                size,
            );
            scene.set_glass(id, &next);
            let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
            let stats = scene.stats();
            assert_eq!(
                (
                    stats.textures_created,
                    stats.gpu_objects_created,
                    stats.blur_retargeted
                ),
                (0, 0, 1),
                "half_res {half_res} {size:?}: a resize within the reserve allocates nothing"
            );
            // The resized chain's uvs round differently in the last bit: a level at most.
            let expected = fresh(&ctx, &next);
            assert!(
                max_diff(&out, &expected) <= 1,
                "half_res {half_res} {size:?}: {} bytes differ, by up to {}",
                differing(&out, &expected),
                max_diff(&out, &expected)
            );
        }
    }
    ctx.no_errors();
}

#[test]
fn a_resize_beyond_the_reserve_reallocates_once() {
    let ctx = Ctx::new();
    let small = glass([320, 180], 2.0, false);
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let id = scene.insert(0, ItemKind::Glass(small.clone()));
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);

    // Larger than the chain was built for: one new chain, two textures.
    let big = resized(small.clone(), [280.0, 150.0]);
    scene.set_glass(id, &big);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(scene.stats().textures_created, 2);
    assert_eq!(scene.stats().blur_retargeted, 0);
    assert_eq!(differing(&out, &fresh(&ctx, &big)), 0);

    // Back and forth inside the grown reserve: nothing more, whatever the size.
    for size in [[200.0, 100.0], [280.0, 150.0], [240.0, 130.0]] {
        let next = resized(small.clone(), size);
        scene.set_glass(id, &next);
        ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
        let stats = scene.stats();
        assert_eq!(
            (stats.textures_created, stats.gpu_objects_created),
            (0, 0),
            "{size:?}"
        );
    }

    // A reserve asked for ahead of time reallocates at the next prepare, once.
    let largest = resized(small, [380.0, 220.0]);
    let rect = largest.draw_rect();
    scene.reserve_glass(id, [rect.w, rect.h]);
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(scene.stats().textures_created, 2);
    scene.set_glass(id, &largest);
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(scene.stats().gpu_objects_created, 0);
    ctx.no_errors();
}

#[test]
fn a_blur_change_still_rebuilds_the_chain() {
    let ctx = Ctx::new();
    let first = glass([320, 180], 2.0, false);
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let id = scene.insert(0, ItemKind::Glass(first));
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);

    // A new sigma (and a move with it) is a different chain: built again, not retargeted.
    let blurrier = glass([300, 170], 4.0, false);
    scene.set_glass(id, &blurrier);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(scene.stats().textures_created, 2);
    assert_eq!(scene.stats().blur_retargeted, 0);
    assert_eq!(differing(&out, &fresh(&ctx, &blurrier)), 0);
    ctx.no_errors();
}

#[test]
fn a_reserve_beyond_the_canvas_is_clamped_to_it() {
    let ctx = Ctx::new();
    let first = glass([320, 180], 2.0, false);
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let id = scene.insert(0, ItemKind::Glass(first));
    // Far larger than any texture the device can make: without the clamp the chain would ask for it.
    scene.reserve_glass(id, [1_000_000, 1_000_000]);
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(scene.stats().textures_created, 2);
    ctx.no_errors();
}

#[test]
fn a_glass_without_blur_moves_without_a_chain() {
    let ctx = Ctx::new();
    let first = glass([320, 180], 0.0, false);
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let id = scene.insert(0, ItemKind::Glass(first.clone()));
    ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    for centre in [[300, 170], [310, 175]] {
        scene.set_glass(
            id,
            &GlassItem {
                centre,
                ..first.clone()
            },
        );
        ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
        let stats = scene.stats();
        assert_eq!(
            (stats.textures_created, stats.blur_retargeted),
            (0, 0),
            "{centre:?}: no chain to move, and none is counted"
        );
    }
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// Quads that move: a quad drawn after every glass costs one uniform write
// ---------------------------------------------------------------------------------------

const AWAY: [f32; 4] = [20.0, 20.0, 40.0, 40.0];

/// One glass at z 0 (centre (320, 180)) and a magenta quad at `z` inserted after it.
fn glass_and_quad(z: i32, rect: [f32; 4]) -> Layout {
    Layout::default()
        .with_glass(0, glass([320, 180], 2.0, false))
        .with_quad(z, flat(rect, MAGENTA))
}

/// Prepares and draws `scene` into whichever output it has.
fn draw(ctx: &Ctx, scene: &mut Scene, target: Option<&wgpu::Texture>) -> Vec<u8> {
    match target {
        Some(target) => ctx.draw_composite(scene, &ctx.backdrop, target),
        None => ctx.draw_layer(scene, [W, H]),
    }
}

/// A fresh scene of `layout` in the same output.
fn fresh_of(ctx: &Ctx, layout: &Layout, composite: bool) -> Vec<u8> {
    if composite {
        ctx.composite_layout(layout)
    } else {
        ctx.layer_layout(layout)
    }
}

/// A scene of `layout` in the output `composite` picks, drawn once.
fn first_frame(
    ctx: &Ctx,
    layout: &Layout,
    composite: bool,
) -> (Scene, Option<wgpu::Texture>, Vec<ItemId>) {
    let (mut scene, target) = if composite {
        let (scene, target) = ctx.composite_scene(&ctx.backdrop);
        (scene, Some(target))
    } else {
        (ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]), None)
    };
    let ids = layout.populate(ctx, &mut scene);
    draw(ctx, &mut scene, target.as_ref());
    (scene, target, ids)
}

#[test]
fn a_quad_after_every_glass_moves_with_one_write_and_no_re_plan() {
    let ctx = Ctx::new();
    for composite in [true, false] {
        // Same z as the glass but inserted later is also "after": the second quad.
        for z in [10, 0] {
            let (mut scene, target, ids) = first_frame(&ctx, &glass_and_quad(z, AWAY), composite);
            // Away, over the lens band, across the edge, resized into the glass, away again.
            for rect in [
                [30.5, 25.0, 40.0, 40.0],
                BAND_QUAD,
                [200.0, 150.0, 40.0, 40.0],
                [180.0, 120.0, 160.0, 120.0],
                [300.0, 300.0, 20.0, 20.0],
                AWAY,
            ] {
                scene.set_quad(ids[1], &quad_of(&flat(rect, MAGENTA), None));
                let out = draw(&ctx, &mut scene, target.as_ref());
                let stats = scene.stats();
                assert!(!stats.replanned, "composite {composite} z {z} {rect:?}");
                assert_eq!(stats.buffers_written, 1, "{rect:?}");
                assert_eq!(
                    differing(&out, &fresh_of(&ctx, &glass_and_quad(z, rect), composite)),
                    0,
                    "composite {composite} z {z} {rect:?}: differs from a fresh scene"
                );
            }
        }
    }
    ctx.no_errors();
}

#[test]
fn a_quad_that_is_not_after_every_glass_re_plans_when_it_moves() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    // Below the only glass, between two glass items, and at the same z but inserted before
    // the glass: the quad's id is the second item of the first two, the first of the third.
    type Build = Box<dyn Fn([f32; 4]) -> Layout>;
    let layouts: [(&str, Build, usize); 3] = [
        (
            "below",
            {
                let g1 = g1.clone();
                Box::new(move |rect| {
                    Layout::default()
                        .with_glass(0, g1.clone())
                        .with_quad(-1, flat(rect, MAGENTA))
                })
            },
            1,
        ),
        (
            "between",
            {
                let (g1, g2) = (g1.clone(), g2.clone());
                Box::new(move |rect| {
                    Layout::default()
                        .with_glass(0, g1.clone())
                        .with_quad(1, flat(rect, MAGENTA))
                        .with_glass(2, g2.clone())
                })
            },
            1,
        ),
        (
            "same z, inserted first",
            {
                let g1 = g1.clone();
                Box::new(move |rect| {
                    Layout::default()
                        .with_quad(0, flat(rect, MAGENTA))
                        .with_glass(0, g1.clone())
                })
            },
            0,
        ),
    ];
    for composite in [true, false] {
        for (name, build, quad_index) in &layouts {
            let (mut scene, target, ids) = first_frame(&ctx, &build(AWAY), composite);
            let id = ids[*quad_index];
            // Into the glass' footprint and out again: a re-plan each time, and the picture of
            // a fresh scene.
            for rect in [BAND_QUAD, [230.0, 160.0, 120.0, 40.0], AWAY] {
                scene.set_quad(id, &quad_of(&flat(rect, MAGENTA), None));
                let out = draw(&ctx, &mut scene, target.as_ref());
                assert!(
                    scene.stats().replanned,
                    "{name} composite {composite} {rect:?}"
                );
                assert_eq!(
                    differing(&out, &fresh_of(&ctx, &build(rect), composite)),
                    0,
                    "{name} composite {composite} {rect:?}: differs from a fresh scene"
                );
            }
        }
    }
    ctx.no_errors();
}

#[test]
fn crossing_a_glass_in_z_or_going_dark_re_plans() {
    let ctx = Ctx::new();
    let (mut scene, target, ids) = first_frame(&ctx, &glass_and_quad(10, BAND_QUAD), true);
    let quad = quad_of(&flat(BAND_QUAD, MAGENTA), None);

    // Over the glass at z 10: nothing is below it. Under it at z -1: the glass depends on it.
    assert_eq!(scene.stats().dependent_glass, 0);
    scene.set_z(ids[1], -1);
    draw(&ctx, &mut scene, target.as_ref());
    assert!(scene.stats().replanned);
    assert_eq!(scene.stats().dependent_glass, 1);

    // Back above: a move is free again, and the quad is drawn over the glass.
    scene.set_z(ids[1], 10);
    draw(&ctx, &mut scene, target.as_ref());
    assert_eq!(scene.stats().dependent_glass, 0);
    scene.set_quad(
        ids[1],
        &quad_of(&flat([240.0, 160.0, 40.0, 40.0], MAGENTA), None),
    );
    let out = draw(&ctx, &mut scene, target.as_ref());
    assert!(!scene.stats().replanned);
    assert_eq!(
        differing(
            &out,
            &fresh_of(&ctx, &glass_and_quad(10, [240.0, 160.0, 40.0, 40.0]), true)
        ),
        0
    );

    // Opacity to 0 stops drawing, opacity back starts: both re-plan.
    for opacity in [0.0, 1.0] {
        scene.set_quad(
            ids[1],
            &Quad {
                opacity,
                ..quad.clone()
            },
        );
        draw(&ctx, &mut scene, target.as_ref());
        assert!(scene.stats().replanned, "opacity {opacity}");
    }
    ctx.no_errors();
}

#[test]
fn items_are_found_by_id_after_adds_and_removes() {
    let ctx = Ctx::new();
    let rects: Vec<[f32; 4]> = (0..6)
        .map(|k| [20.0 + 50.0 * k as f32, 20.0, 40.0, 40.0])
        .collect();
    let mut layout = Layout::default().with_glass(0, glass([320, 180], 2.0, false));
    for rect in &rects {
        layout = layout.with_quad(10, flat(*rect, MAGENTA));
    }
    let (mut scene, target, ids) = first_frame(&ctx, &layout, true);

    // Remove two in the middle, add one at the end, then change the survivors by id.
    scene.remove(ids[2]);
    scene.remove(ids[4]);
    let added = scene.insert(
        10,
        ItemKind::Quad(quad_of(&flat([100.0, 300.0, 40.0, 40.0], MAGENTA), None)),
    );
    let mut expected = Layout::default().with_glass(0, glass([320, 180], 2.0, false));
    let mut live = vec![];
    for (k, rect) in rects.iter().enumerate() {
        if k != 1 && k != 3 {
            // quad k is ids[k + 1]
            live.push((ids[k + 1], *rect));
        }
    }
    live.push((added, [100.0, 300.0, 40.0, 40.0]));
    for (_, rect) in &mut live {
        rect[1] = 300.0 - rect[1] / 2.0;
    }
    for (id, rect) in &live {
        scene.set_quad(*id, &quad_of(&flat(*rect, MAGENTA), None));
    }
    for (_, rect) in &live {
        expected = expected.with_quad(10, flat(*rect, MAGENTA));
    }
    let out = draw(&ctx, &mut scene, target.as_ref());
    assert_eq!(differing(&out, &fresh_of(&ctx, &expected, true)), 0);

    // A removed id is unknown: setters do nothing and ask for no frame.
    scene.set_quad(ids[2], &quad_of(&flat(AWAY, MAGENTA), None));
    assert!(!scene.prepare(&ctx.gpu).unwrap());
    ctx.no_errors();
}
