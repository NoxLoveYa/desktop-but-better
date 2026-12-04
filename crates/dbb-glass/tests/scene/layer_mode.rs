use dbb_glass::{
    gpu::Rect,
    layers::{ItemKind, SceneOutput},
};

use super::support::*;

// ---------------------------------------------------------------------------------------
// Test 17: unblurred dependent glass (snapshot path)
// ---------------------------------------------------------------------------------------

#[test]
fn unblurred_dependent_glass_is_within_one_level_of_the_reference() {
    let ctx = Ctx::new();
    // A blurred glass below an unblurred one.
    let items = [glass([260, 180], 2.0, false), glass([380, 200], 0.0, false)];
    let reference = ctx.stacked_reference(&items);
    let out = ctx.composite_of(&[(0, items[0].clone()), (1, items[1].clone())]);
    let max = max_diff(&out, &reference);
    eprintln!("snapshot path vs reference: max {max}");
    assert!(max <= 1, "max difference {max}");
    // The scene did take the snapshot path, and the reference is not trivially equal.
    assert!(differing(&out, &ctx.composite_of(&[(0, items[0].clone())])) > 0);

    // An unblurred glass below an unblurred one.
    let items = [glass([260, 180], 0.0, false), glass([380, 200], 0.0, false)];
    let reference = ctx.stacked_reference(&items);
    let out = ctx.composite_of(&[(0, items[0].clone()), (1, items[1].clone())]);
    let max = max_diff(&out, &reference);
    eprintln!("snapshot over unblurred vs reference: max {max}");
    assert!(max <= 1, "max difference {max}");
}

// ---------------------------------------------------------------------------------------
// Tests 15 and 16: Layer equals Composite, Layer validity
// ---------------------------------------------------------------------------------------

/// The scenes compared in layer mode: glass pairs and chains with every blur kind, a quad
/// below and above a glass (test 13 and 12), a quad between two glass items, and the dock.
fn layer_scenes() -> Vec<(&'static str, Layout)> {
    let [g1, g2] = pair();
    let lonely = glass([520, 90], 2.0, false);
    let g = glass([320, 180], 2.0, false);
    vec![
        ("pair", Layout::glass(&[(0, g1.clone()), (1, g2.clone())])),
        (
            "chain of three",
            Layout::glass(&[
                (0, glass([260, 180], 2.0, false)),
                (1, glass([380, 200], 0.0, false)),
                (2, glass([330, 150], 3.0, true)),
            ]),
        ),
        (
            "pair and a lonely glass",
            Layout::glass(&[(0, g1), (1, g2), (5, lonely)]),
        ),
        (
            "quad below glass",
            Layout::default()
                .with_glass(0, g.clone())
                .with_quad(-1, flat(BAND_QUAD, MAGENTA)),
        ),
        (
            "quad above glass",
            Layout::default()
                .with_glass(0, g.clone())
                .with_quad(1, flat(BAND_QUAD, MAGENTA)),
        ),
        (
            "image quad below unblurred glass",
            Layout::default()
                .with_image(checker(), 40, 40)
                .with_glass(0, glass([320, 180], 0.0, false))
                .with_quad(-1, textured([232.0, 150.0, 40.0, 40.0], 8.0, 0)),
        ),
        ("quad between two glass", sandwich()),
        ("dock", dock()),
    ]
}

#[test]
fn layer_over_the_backdrop_equals_composite() {
    let ctx = Ctx::new();
    for (name, layout) in layer_scenes() {
        let composite = ctx.composite_layout(&layout);
        let layer = ctx.layer_layout(&layout);
        let over = over_on_cpu(&layer, &ctx.pixels, W, CANVAS);
        assert!(differing(&over, &ctx.pixels) > 0, "{name}: nothing drawn");

        let area = layout.union();
        let (mut sum, mut n, mut max) = (0u64, 0u64, 0u8);
        for y in area.y..area.y + area.h as i32 {
            for x in area.x..area.x + area.w as i32 {
                let i = ((y as u32 * W + x as u32) * 4) as usize;
                for c in 0..3 {
                    let d = over[i + c].abs_diff(composite[i + c]);
                    sum += u64::from(d);
                    n += 1;
                    max = max.max(d);
                }
            }
        }
        let mean = sum as f64 / n as f64;
        eprintln!("{name}: layer vs composite max {max}, mean {mean:.4}");
        assert!(max <= 2, "{name}: max {max}");
        assert!(mean <= 0.3, "{name}: mean {mean}");
    }
}

#[test]
fn layer_is_a_valid_premultiplied_layer() {
    let ctx = Ctx::new();
    for (name, layout) in layer_scenes() {
        let layer = ctx.layer_layout(&layout);
        let stats = layer_stats(&layer);
        assert_eq!(stats.invalid_premultiplied, 0, "{name}: rgb > alpha");
        assert_eq!(stats.dirty_transparent, 0, "{name}: rgb on transparent");
        assert!(stats.opaque + stats.partial > 0, "{name}: nothing drawn");

        // Transparent black outside every item's bounds.
        let bounds = layout.bounds();
        for y in 0..H as i32 {
            for x in 0..W as i32 {
                let inside = bounds.iter().any(|r| {
                    (r.x..r.x + r.w as i32).contains(&x) && (r.y..r.y + r.h as i32).contains(&y)
                });
                if !inside {
                    let i = ((y as u32 * W + x as u32) * 4) as usize;
                    assert_eq!(&layer[i..i + 4], &[0; 4], "{name}: pixel {x},{y}");
                }
            }
        }
    }
}

#[test]
fn offset_and_clipped_layer_equals_the_crop_of_a_canvas_layer() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    let items = [(0, g1), (1, g2)];
    let full = ctx.layer_of(&items);

    // A layer window that cuts both draw rects (the second one sticks out on the right),
    // and does not start at the canvas origin: `W` and the layer have different origins.
    let window = Rect {
        x: 150,
        y: 100,
        w: 300,
        h: 200,
    };
    let mut scene = ctx.layer_scene(&ctx.backdrop, [window.x, window.y], [window.w, window.h]);
    for (z, item) in &items {
        scene.insert(*z, ItemKind::Glass(item.clone()));
    }
    let out = ctx.draw_layer(&mut scene, [window.w, window.h]);
    assert_eq!(differing(&out, &crop(&full, W, window)), 0);

    // Moving the window rewrites the uniforms and rebuilds nothing.
    let moved = Rect {
        x: 200,
        y: 60,
        w: 300,
        h: 200,
    };
    scene.set_output(SceneOutput::Layer {
        origin: [moved.x, moved.y],
        size: [moved.w, moved.h],
        clear: wgpu::Color::TRANSPARENT,
    });
    let out = ctx.draw_layer(&mut scene, [moved.w, moved.h]);
    assert_eq!(scene.stats().textures_created, 0);
    assert_eq!(differing(&out, &crop(&full, W, moved)), 0);
    ctx.no_errors();
}

#[test]
fn a_new_backdrop_texture_rebuilds_what_reads_it() {
    let ctx = Ctx::new();
    let [g1, g2] = pair();
    let inverted: Vec<u8> = ctx
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [255 - p[0], 255 - p[1], 255 - p[2], 255])
        .collect();
    let other = ctx.gpu.upload_rgba8("other backdrop", &inverted, W, H);

    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    scene.insert(0, ItemKind::Glass(g1.clone()));
    scene.insert(1, ItemKind::Glass(g2.clone()));
    let before = ctx.draw_layer(&mut scene, [W, H]);

    scene.set_backdrop(&other);
    let after = ctx.draw_layer(&mut scene, [W, H]);
    assert!(differing(&before, &after) > 0);

    let mut fresh = ctx.layer_scene(&other, [0, 0], [W, H]);
    fresh.insert(0, ItemKind::Glass(g1));
    fresh.insert(1, ItemKind::Glass(g2));
    assert_eq!(differing(&after, &ctx.draw_layer(&mut fresh, [W, H])), 0);
    ctx.no_errors();
}

#[test]
fn bgra_backdrop_with_alpha_zero_gives_the_same_layer() {
    let ctx = Ctx::new();
    let swizzled: Vec<u8> = ctx
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0], 0])
        .collect();
    let bgra = ctx
        .gpu
        .backdrop_texture("bgra backdrop", W, H, wgpu::TextureFormat::Bgra8Unorm);
    ctx.gpu.queue.write_texture(
        bgra.as_image_copy(),
        &swizzled,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 4),
            rows_per_image: Some(H),
        },
        wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
    );
    for (name, layout) in layer_scenes() {
        let expected = ctx.layer_layout(&layout);
        let mut scene = ctx.layer_scene(&bgra, [0, 0], [W, H]);
        layout.populate(&ctx, &mut scene);
        let out = ctx.draw_layer(&mut scene, [W, H]);
        assert_eq!(differing(&out, &expected), 0, "{name}");
    }
    ctx.no_errors();
}
