use dbb_glass::{GlassItem, GlassParams, ItemKind, Shape};

use super::support::*;

/// An overlay glass of the standard 200x100 test size.
fn overlay_item(centre: [i32; 2]) -> GlassItem {
    GlassItem {
        centre,
        params: GlassParams {
            overlay: true,
            ..glass(centre, 2.0, false).params
        },
    }
}

fn at(data: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [data[i], data[i + 1], data[i + 2], data[i + 3]]
}

#[test]
fn overlay_glass_costs_one_pass_and_reads_no_backdrop() {
    let ctx = Ctx::new();
    let item = overlay_item([320, 180]);
    let rect = item.draw_rect();
    let draw = |ctx: &Ctx, backdrop: &wgpu::Texture, with_quad_below: bool| {
        let mut scene = ctx.layer_scene(backdrop, [rect.x, rect.y], [rect.w, rect.h]);
        if with_quad_below {
            // Under the glass: a blurred glass would be dependent and read the composite.
            let quad = flat([260.0, 150.0, 120.0, 60.0], MAGENTA);
            scene.insert(-1, ItemKind::Quad(quad_of(&quad, None)));
        }
        scene.insert(0, ItemKind::Glass(item.clone()));
        let out = ctx.draw_layer(&mut scene, [rect.w, rect.h]);
        (out, scene.stats())
    };

    let (plain, stats) = draw(&ctx, &ctx.backdrop, false);
    // One target pass, no blur chain, no snapshot, no work texture, nothing dependent.
    assert_eq!(stats.passes, 1);
    assert_eq!(stats.textures_created, 0);
    assert_eq!(stats.dependent_glass, 0);
    assert!(!stats.work_allocated);
    let (with_quad, stats) = draw(&ctx, &ctx.backdrop, true);
    assert_eq!((stats.passes, stats.dependent_glass), (1, 0));
    assert_eq!(stats.work_region, None);

    // The backdrop is never read: a different one gives the same pixels, and the quad below the
    // glass does not show through the overlay (it draws first, the glass has no body).
    let grey = ctx
        .gpu
        .upload_rgba8("grey", &[128u8; (W * H * 4) as usize], W, H);
    let (other, _) = draw(&ctx, &grey, false);
    assert_eq!(differing(&plain, &other), 0);
    assert!(differing(&plain, &with_quad) > 0);
    ctx.no_errors();
}

#[test]
fn overlay_layer_is_valid_and_leaves_the_body_to_dwm() {
    let ctx = Ctx::new();
    let item = overlay_item([320, 180]);
    let (layer, rect) = ctx.single_layer(&item);
    let stats = layer_stats(&layer);
    assert_eq!(
        (stats.invalid_premultiplied, stats.dirty_transparent),
        (0, 0)
    );
    // Deep inside: nothing drawn (the hairlines, glow and dark line are all within a few px).
    assert_eq!(at(&layer, rect.w, rect.w / 2, rect.h / 2), [0, 0, 0, 0]);
    let margin = item.params.resolve().margin;
    // Top middle: a white hairline over the body, premultiplied (alpha = colour).
    let top = at(&layer, rect.w, rect.w / 2, margin);
    assert!(
        top[3] > 100 && top[..3].iter().all(|&c| c == top[3]),
        "{top:?}"
    );
    // Left middle: the dark line, black with alpha.
    let left = at(&layer, rect.w, margin, rect.h / 2);
    assert!(left[3] > 60 && left[..3] == [0, 0, 0], "{left:?}");
    ctx.no_errors();
}

#[test]
fn overlay_film_outside_the_shape_is_the_glass_film() {
    let ctx = Ctx::new();
    // The shader's shadow reads the backdrop for its light cut; the overlay does not, so the
    // reference has the cut off too.
    let mut plain = overlay_item([320, 180]);
    plain.params.overlay = false;
    plain.params.shadow_light_cut = 0.0;
    let overlay = overlay_item([320, 180]);
    let (reference, rect) = ctx.single_layer(&plain);
    let (got, _) = ctx.single_layer(&overlay);

    let shape = Shape::from_params(&overlay.params);
    let mut outside = 0;
    for y in 0..rect.h {
        for x in 0..rect.w {
            let dx = x as f32 + 0.5 - rect.w as f32 / 2.0;
            let dy = y as f32 + 0.5 - rect.h as f32 / 2.0;
            if shape.sdf(dx, dy) >= 1.0 {
                outside += 1;
                assert_eq!(
                    at(&got, rect.w, x, y),
                    at(&reference, rect.w, x, y),
                    "pixel {x},{y}"
                );
            }
        }
    }
    assert!(outside > 3000, "{outside}");
    ctx.no_errors();
}
