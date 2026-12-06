use dbb_glass::{
    content::quad_bounds, Alpha, Fill, GlassItem, ImageError, ImageId, ItemId, ItemKind, Quad,
    Rect, RectF, Scene, SceneError,
};

use super::support::*;

// ---------------------------------------------------------------------------------------
// Images by id
// ---------------------------------------------------------------------------------------

#[test]
fn images_are_shared_replaced_and_removed_by_id() {
    let ctx = Ctx::new();
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let image = ctx.image(&mut scene, &solid_image([255, 0, 0, 255], 8, 8), 8, 8);
    let quad = |rect, image| Quad {
        image,
        ..quad_of(&textured(rect, 0.0, 0), None)
    };
    let small = scene.insert(
        0,
        ItemKind::Quad(quad([100.0, 100.0, 8.0, 8.0], Some(image))),
    );
    // Scaled up: many quads, one texture.
    let big = scene.insert(
        0,
        ItemKind::Quad(quad([200.0, 100.0, 16.0, 16.0], Some(image))),
    );
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 104, 104), [255, 0, 0, 255]);
    assert_eq!(px(&out, 208, 108), [255, 0, 0, 255]);

    // Re-rasterised at another size: the pixels change, nothing is re-planned, and both
    // quads get one uniform write.
    ctx.gpu.wait();
    scene
        .replace_image(
            &ctx.gpu,
            image,
            &solid_image([0, 0, 255, 255], 4, 4),
            4,
            4,
            Alpha::Straight,
        )
        .unwrap();
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert!(!scene.stats().replanned);
    assert_eq!(scene.stats().buffers_written, 2);
    assert_eq!(scene.stats().textures_created, 0);
    assert_eq!(px(&out, 104, 104), [0, 0, 255, 255]);
    assert_eq!(px(&out, 208, 108), [0, 0, 255, 255]);

    // In use: refused. Unused: freed, once.
    assert_eq!(
        scene.remove_image(image),
        Err(SceneError::ImageInUse { id: image })
    );
    scene.set_quad(small, &quad([100.0, 100.0, 8.0, 8.0], None));
    assert_eq!(
        scene.remove_image(image),
        Err(SceneError::ImageInUse { id: image })
    );
    scene.remove(big);
    assert_eq!(scene.remove_image(image), Ok(()));
    assert_eq!(
        scene.remove_image(image),
        Err(SceneError::UnknownImage { id: image })
    );
    // The quad without an image is the white rect.
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 104, 104), [255, 255, 255, 255]);

    // Bad uploads are errors, not wgpu failures.
    assert_eq!(
        scene.add_image(&ctx.gpu, &[0; 15], 2, 2, Alpha::Straight),
        Err(SceneError::BadImage(ImageError::WrongLength {
            expected: 16,
            got: 15
        }))
    );
    assert_eq!(
        scene.replace_image(&ctx.gpu, image, &[0; 16], 2, 2, Alpha::Straight),
        Err(SceneError::UnknownImage { id: image })
    );
    ctx.no_errors();
}

#[test]
fn a_quad_with_an_unknown_image_is_an_error_when_it_would_draw() {
    let ctx = Ctx::new();
    let mut other = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let foreign = ctx.image(&mut other, &solid_image([9; 4], 2, 2), 2, 2);

    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let stray = Quad {
        image: Some(foreign),
        ..quad_of(&textured([10.0, 10.0, 8.0, 8.0], 0.0, 0), None)
    };
    let id = scene.insert(0, ItemKind::Quad(stray.clone()));
    assert_eq!(
        scene.prepare(&ctx.gpu),
        Err(SceneError::UnknownImage { id: foreign })
    );
    // Hidden quads and quads that cannot draw are not checked.
    scene.set_visible(id, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    scene.set_visible(id, true);
    assert!(scene.prepare(&ctx.gpu).is_err());
    scene.set_quad(
        id,
        &Quad {
            image: None,
            ..stray
        },
    );
    assert!(scene.prepare(&ctx.gpu).unwrap());
    ctx.no_errors();
}

#[test]
fn a_look_only_change_to_an_unknown_image_is_an_error_not_a_white_quad() {
    let ctx = Ctx::new();
    // The first image of another scene: the same index as `red` below, so only the scene
    // tag tells them apart.
    let mut other = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let foreign = ctx.image(&mut other, &solid_image([9; 4], 2, 2), 2, 2);

    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let red = ctx.image(&mut scene, &solid_image([255, 0, 0, 255], 8, 8), 8, 8);
    let blue = ctx.image(&mut scene, &solid_image([0, 0, 255, 255], 8, 8), 8, 8);
    assert_ne!(red, foreign);
    let on = |image| Quad {
        image: Some(image),
        ..quad_of(&textured([10.0, 10.0, 8.0, 8.0], 0.0, 0), None)
    };
    let id = scene.insert(0, ItemKind::Quad(on(red)));
    assert!(scene.prepare(&ctx.gpu).unwrap());

    // Another scene's image, same rect and opacity: a look-only change, which does not
    // re-plan, so it used to bind the white texture and succeed.
    scene.set_quad(id, &on(foreign));
    assert_eq!(
        scene.prepare(&ctx.gpu),
        Err(SceneError::UnknownImage { id: foreign })
    );
    assert!(!scene.stats().replanned);
    // The scene stays dirty until the cause is fixed.
    assert!(scene.prepare(&ctx.gpu).is_err());
    scene.set_quad(id, &on(blue));
    let out = ctx.draw_layer(&mut scene, [W, H]);
    assert_eq!(px(&out, 12, 12), [0, 0, 255, 255], "the fixed quad is blue");

    // An image that was removed: same thing.
    scene.set_quad(id, &on(red));
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(scene.remove_image(blue), Ok(()));
    scene.set_quad(id, &on(blue));
    assert_eq!(
        scene.prepare(&ctx.gpu),
        Err(SceneError::UnknownImage { id: blue })
    );
    // A hidden quad is not checked until it is shown.
    scene.set_visible(id, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    scene.set_visible(id, true);
    assert_eq!(
        scene.prepare(&ctx.gpu),
        Err(SceneError::UnknownImage { id: blue })
    );
    scene.set_quad(id, &on(red));
    let out = ctx.draw_layer(&mut scene, [W, H]);
    assert_eq!(px(&out, 12, 12), [255, 0, 0, 255]);
    ctx.no_errors();
}

#[test]
fn a_quad_without_width_draws_nothing_and_causes_no_dependency() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    let composite = ctx.composite_of(&[(0, g.clone())]);
    let layer = ctx.layer_of(&[(0, g.clone())]);
    // Zero width at a fractional x (it used to cover half of column 232), zero height at a
    // fractional y, and a negative width.
    for rect in [
        [232.5, 150.0, 0.0, 40.0],
        [232.0, 150.5, 40.0, 0.0],
        [232.5, 150.0, -3.0, 40.0],
    ] {
        for z in [-1, 1] {
            let layout = Layout::default()
                .with_glass(0, g.clone())
                .with_quad(z, flat(rect, MAGENTA));
            assert_eq!(
                differing(&ctx.composite_layout(&layout), &composite),
                0,
                "composite {rect:?} z {z}"
            );
            assert_eq!(
                differing(&ctx.layer_layout(&layout), &layer),
                0,
                "layer {rect:?} z {z}"
            );
        }
        // Below the glass it would be a dependency (a work pass, a blur reading `W`); it is
        // not: the plan is the lone glass, blur H, blur V, target.
        let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
        Layout::default()
            .with_glass(0, g.clone())
            .with_quad(-1, flat(rect, MAGENTA))
            .populate(&ctx, &mut scene);
        scene.prepare(&ctx.gpu).unwrap();
        assert_eq!(scene.stats().dependent_glass, 0, "{rect:?}");
        assert_eq!(scene.passes(), ["blur H #0", "blur V #0", "target"]);
    }
    ctx.no_errors();
}

#[test]
fn changing_a_hidden_item_asks_for_no_frame_until_it_is_shown() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    let green = [0.0, 1.0, 0.0, 1.0];
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let glass_id = scene.insert(0, ItemKind::Glass(g.clone()));
    let quad = quad_of(&flat(BAND_QUAD, MAGENTA), None);
    let quad_id = scene.insert(1, ItemKind::Quad(quad.clone()));
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.prepare(&ctx.gpu).unwrap());

    // A hidden quad: a look change, then a move.
    scene.set_visible(quad_id, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let moved_rect = [
        BAND_QUAD[0] + 10.0,
        BAND_QUAD[1],
        BAND_QUAD[2],
        BAND_QUAD[3],
    ];
    let recoloured = quad_of(&flat(BAND_QUAD, green), None);
    scene.set_quad(quad_id, &recoloured);
    assert!(!scene.prepare(&ctx.gpu).unwrap(), "hidden quad, look");
    scene.set_quad(quad_id, &quad_of(&flat(moved_rect, green), None));
    assert!(!scene.prepare(&ctx.gpu).unwrap(), "hidden quad, move");

    // A hidden glass: a look change, then a move.
    scene.set_visible(glass_id, false);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let mut look = g.clone();
    look.params.rim_peak += 0.1;
    scene.set_glass(glass_id, &look);
    assert!(!scene.prepare(&ctx.gpu).unwrap(), "hidden glass, look");
    let mut moved = look.clone();
    moved.centre = [330, 185];
    scene.set_glass(glass_id, &moved);
    assert!(!scene.prepare(&ctx.gpu).unwrap(), "hidden glass, move");

    // Shown again, both draw what was set while they were hidden.
    scene.set_visible(glass_id, true);
    scene.set_visible(quad_id, true);
    let out = ctx.draw_layer(&mut scene, [W, H]);
    let fresh = ctx.layer_layout(
        &Layout::default()
            .with_glass(0, moved)
            .with_quad(1, flat(moved_rect, green)),
    );
    assert_eq!(differing(&out, &fresh), 0);
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// Test 18 (quads): events
// ---------------------------------------------------------------------------------------

#[test]
fn quad_changes_cost_what_the_dirty_table_says() {
    let ctx = Ctx::new();
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    let g = glass([320, 180], 2.0, false);
    let image = ctx.image(&mut scene, &checker(), 40, 40);
    let other = ctx.image(&mut scene, &solid_image([0, 255, 0, 255], 4, 4), 4, 4);
    scene.insert(0, ItemKind::Glass(g.clone()));
    let base = Quad {
        image: Some(image),
        ..quad_of(&textured(BAND_QUAD, 0.0, 0), None)
    };
    let id = scene.insert(1, ItemKind::Quad(base.clone()));

    assert!(scene.prepare(&ctx.gpu).unwrap());
    let first = scene.stats();
    assert!(first.replanned);
    assert_eq!(
        first.textures_created, 2,
        "the blur chain; the quad needs none"
    );
    assert_eq!(first.buffers_written, 2, "glass and quad");
    assert!(!scene.prepare(&ctx.gpu).unwrap());
    let idle = scene.stats();
    assert_eq!((idle.buffers_written, idle.textures_created), (0, 0));

    // Equal values change nothing.
    scene.set_quad(id, &base);
    assert!(!scene.prepare(&ctx.gpu).unwrap());

    assert_look_only_changes(&ctx, &mut scene, id, &base, other);

    // New pixels in the same image: a uniform write and a bind group, no re-plan.
    scene
        .replace_image(&ctx.gpu, image, &checker(), 40, 40, Alpha::Premultiplied)
        .unwrap();
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(!stats.replanned);
    assert_eq!((stats.buffers_written, stats.textures_created), (1, 0));

    assert_hidden_quad_costs_nothing(&ctx, &mut scene, id, &base, &g);

    // A move of a quad drawn after every glass (z 1 over the glass at z 0) is one uniform
    // write: the plan cannot read its bounds (below a glass it re-plans: `moving.rs`).
    let moved = Quad {
        rect: RectF {
            x: 236.0,
            ..base.rect
        },
        ..base.clone()
    };
    scene.set_quad(id, &moved);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(!stats.replanned);
    assert_eq!((stats.buffers_written, stats.textures_created), (1, 0));

    assert_work_texture_is_kept(&ctx, &mut scene, id, &base);

    // The picture after all that is the one a fresh scene draws.
    let out = ctx.draw_layer(&mut scene, [W, H]);
    let fresh = ctx.layer_layout(
        &Layout::default()
            .with_image(checker(), 40, 40)
            .with_glass(0, g)
            .with_quad(-1, textured(BAND_QUAD, 0.0, 0)),
    );
    assert_eq!(differing(&out, &fresh), 0);
    ctx.no_errors();
}

/// Look-only changes: one uniform write, no re-plan, no texture.
fn assert_look_only_changes(ctx: &Ctx, scene: &mut Scene, id: ItemId, base: &Quad, other: ImageId) {
    let looks: Vec<(&str, Quad)> = vec![
        (
            "tint",
            Quad {
                fill: Fill::Solid([1.0, 0.5, 0.5, 1.0]),
                ..base.clone()
            },
        ),
        (
            "radius",
            Quad {
                corner_radius_px: 9.0,
                ..base.clone()
            },
        ),
        (
            "opacity 1 to 0.5",
            Quad {
                opacity: 0.5,
                ..base.clone()
            },
        ),
        (
            "image swap",
            Quad {
                image: Some(other),
                ..base.clone()
            },
        ),
        (
            "image removed",
            Quad {
                image: None,
                ..base.clone()
            },
        ),
        ("back to the start", base.clone()),
    ];
    for (name, quad) in looks {
        scene.set_quad(id, &quad);
        assert!(scene.prepare(&ctx.gpu).unwrap(), "{name}");
        let stats = scene.stats();
        assert!(!stats.replanned, "{name}: replanned");
        assert_eq!(
            (stats.buffers_written, stats.textures_created),
            (1, 0),
            "{name}"
        );
        assert!(!scene.prepare(&ctx.gpu).unwrap(), "{name}: idle");
    }
}

/// Opacity to 0 re-plans; staying at 0 writes nothing; back above 0 re-plans.
fn assert_hidden_quad_costs_nothing(
    ctx: &Ctx,
    scene: &mut Scene,
    id: ItemId,
    base: &Quad,
    g: &GlassItem,
) {
    let hidden = Quad {
        opacity: 0.0,
        ..base.clone()
    };
    scene.set_quad(id, &hidden);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(scene.stats().replanned);
    assert_eq!(scene.stats().dependent_glass, 0);
    let out = ctx.draw_layer(scene, [W, H]);
    assert_eq!(differing(&out, &ctx.layer_of(&[(0, g.clone())])), 0);
    // A quad that is not drawn (opacity 0) is not in the draw order: changing its look asks
    // for no frame and writes nothing, like `replace_image` on it.
    scene.set_quad(
        id,
        &Quad {
            fill: Fill::Solid([0.3; 4]),
            ..hidden
        },
    );
    assert!(!scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    assert!(!stats.replanned);
    assert_eq!(stats.buffers_written, 0);
    scene.set_quad(id, base);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(scene.stats().replanned);
}

/// A set_z below the glass makes it dependent: W is allocated once, then reused.
fn assert_work_texture_is_kept(ctx: &Ctx, scene: &mut Scene, id: ItemId, base: &Quad) {
    scene.set_quad(id, base);
    scene.set_z(id, -1);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(scene.stats().work_allocated);
    assert_eq!(scene.stats().dependent_glass, 1);
    scene.set_z(id, 1);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(scene.stats().dependent_glass, 0);
    scene.set_z(id, -1);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert!(!scene.stats().work_allocated, "W is kept");
    assert_eq!(scene.stats().dependent_glass, 1);
}

// ---------------------------------------------------------------------------------------
// Test 19 (quads): clipping
// ---------------------------------------------------------------------------------------

#[test]
fn quads_sticking_out_of_the_target_are_clipped_without_wgpu_errors() {
    let ctx = Ctx::new();
    let (w, h) = (W as f32, H as f32);
    let rects = [
        [-20.0, 100.0, 60.0, 60.0],
        [w - 30.0, h - 30.0, 60.0, 60.0],
        [w - 10.0, -10.0, 40.0, 40.0],
        // Entirely outside the canvas.
        [-100.0, -100.0, 50.0, 50.0],
        [w + 10.0, 10.0, 20.0, 20.0],
    ];
    let mut layout = Layout::default();
    for rect in rects {
        layout = layout.with_quad(0, flat(rect, MAGENTA));
    }

    let mut expected = ctx.pixels.clone();
    let mut expected_layer = vec![0u8; expected.len()];
    for rect in rects {
        paint_rect(&mut expected, quad_bounds(rect), MAGENTA8);
        paint_rect(&mut expected_layer, quad_bounds(rect), MAGENTA8);
    }
    assert_eq!(differing(&ctx.composite_layout(&layout), &expected), 0);
    let full = ctx.layer_layout(&layout);
    assert_eq!(differing(&full, &expected_layer), 0);

    // A layer window that cuts the quads too, away from the canvas origin.
    let window = Rect {
        x: 500,
        y: 40,
        w: 140,
        h: 200,
    };
    let mut scene = ctx.layer_scene(&ctx.backdrop, [window.x, window.y], [window.w, window.h]);
    layout.populate(&ctx, &mut scene);
    let out = ctx.draw_layer(&mut scene, [window.w, window.h]);
    assert_eq!(differing(&out, &crop(&full, W, window)), 0);
    ctx.no_errors();
}

#[test]
fn a_quad_outside_the_canvas_below_a_dependent_glass_is_clipped_in_the_work_texture() {
    let ctx = Ctx::new();
    // The glass sits in the top-left corner (its draw rect, margin included, is flush with
    // it); the magenta quad below it sticks out of the canvas, so it is drawn into W
    // (canvas-sized) and into the layer, clipped by both.
    let rect = glass([0, 0], 2.0, false).params.draw_rect([0, 0]);
    let corner = [(rect.w / 2) as i32, (rect.h / 2) as i32];
    let layout = Layout::default()
        .with_glass(0, glass(corner, 2.0, false))
        .with_quad(-1, flat([-30.0, -30.0, 100.0, 100.0], MAGENTA));
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    layout.populate(&ctx, &mut scene);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(scene.stats().dependent_glass, 1);
    assert!(scene.passes().contains(&"work".to_string()));
    let layer = ctx.draw_layer(&mut scene, [W, H]);
    assert_eq!(px(&layer, 5, 5), MAGENTA8);
    let composite = ctx.composite_layout(&layout);
    let over = over_on_cpu(&layer, &ctx.pixels, W, CANVAS);
    assert!(max_diff(&over, &composite) <= 2);
    ctx.no_errors();
}
