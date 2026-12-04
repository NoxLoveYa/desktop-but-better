use dbb_glass::{
    content::{premultiply_rgba8, quad_bounds},
    gpu::Rect,
    layers::ItemKind,
};

use super::support::*;

// ---------------------------------------------------------------------------------------
// Test 12: content above glass is not refracted
// ---------------------------------------------------------------------------------------

#[test]
fn content_above_glass_is_sharp_and_leaves_the_glass_unchanged() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    let zone = quad_bounds(BAND_QUAD);
    let glass_only = [
        ("composite", ctx.composite_of(&[(0, g.clone())])),
        ("layer", ctx.layer_of(&[(0, g.clone())])),
    ];
    let texels = checker();
    for (mode, reference) in &glass_only {
        let composite = *mode == "composite";
        let run = |layout: &Layout| {
            if composite {
                ctx.composite_layout(layout)
            } else {
                ctx.layer_layout(layout)
            }
        };
        let base = || Layout::default().with_glass(0, g.clone());

        // An opaque magenta quad: exactly magenta inside, the glass render around it.
        let out = run(&base().with_quad(1, flat(BAND_QUAD, MAGENTA)));
        check_zone(&format!("{mode} magenta"), &out, reference, zone, |_, _| {
            MAGENTA8
        });
        assert!(differing(&out, reference) > 0, "the quad drew nothing");

        // A checker image quad: the texels, exactly (unscaled, integer-aligned, opaque).
        let out = run(&base()
            .with_image(checker(), 40, 40)
            .with_quad(1, textured(BAND_QUAD, 0.0, 0)));
        check_zone(&format!("{mode} checker"), &out, reference, zone, |x, y| {
            let t = (((y - zone.y as u32) * 40 + (x - zone.x as u32)) * 4) as usize;
            [texels[t], texels[t + 1], texels[t + 2], texels[t + 3]]
        });

        // A rounded quad on a fractional rect: nothing outside its bounds changes, and
        // the middle is solid.
        let rounded = QuadSpec {
            radius: 12.0,
            ..flat([232.5, 150.25, 40.0, 40.0], MAGENTA)
        };
        let bounds = quad_bounds(rounded.rect);
        let out = run(&base().with_quad(1, rounded));
        assert_eq!(px(&out, 252, 170), MAGENTA8, "{mode} rounded centre");
        for y in 0..H {
            for x in 0..W {
                if !inside(bounds, x, y) {
                    assert_eq!(px(&out, x, y), px(reference, x, y), "{mode}: {x},{y}");
                }
            }
        }
    }

    // A translucent texel over the composite: src + dst * (1 - a), within one level.
    let half_red: Vec<u8> = (0..40 * 40).flat_map(|_| [255, 0, 0, 128]).collect();
    let premultiplied = premultiply_rgba8(&half_red);
    let layout = Layout::default()
        .with_glass(0, g)
        .with_image(half_red, 40, 40)
        .with_quad(1, textured(BAND_QUAD, 0.0, 0));
    let out = ctx.composite_layout(&layout);
    let reference = &glass_only[0].1;
    for y in zone.y as u32..zone.y as u32 + zone.h {
        for x in zone.x as u32..zone.x as u32 + zone.w {
            let (o, r) = (px(&out, x, y), px(reference, x, y));
            for c in 0..3 {
                let want =
                    f64::from(premultiplied[c]) + f64::from(r[c]) * f64::from(255 - 128) / 255.0;
                assert!((f64::from(o[c]) - want).abs() <= 1.0, "{x},{y} channel {c}");
            }
        }
    }
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// Test 13: content below glass is refracted
// ---------------------------------------------------------------------------------------

#[test]
fn content_below_glass_is_refracted_like_a_baked_backdrop() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    let zone = quad_bounds(BAND_QUAD);
    let glass_only = ctx.composite_of(&[(0, g.clone())]);
    let glass_rect = g.draw_rect();

    type Paint = fn(&mut [u8], Rect);
    let cases: [(&str, Layout, Paint); 2] = [
        (
            "magenta",
            Layout::default()
                .with_glass(0, g.clone())
                .with_quad(-1, flat(BAND_QUAD, MAGENTA)),
            |p, r| paint_rect(p, r, MAGENTA8),
        ),
        (
            "checker",
            Layout::default()
                .with_image(checker(), 40, 40)
                .with_glass(0, g.clone())
                .with_quad(-1, textured(BAND_QUAD, 0.0, 0)),
            paint_checker,
        ),
    ];
    for (name, layout, paint) in cases {
        let (baked, _) = ctx.baked_backdrop(|pixels| paint(pixels, zone));
        let reference = ctx.single_composite(&baked, &g);
        let out = ctx.composite_layout(&layout);
        assert_eq!(differing(&out, &reference), 0, "{name}");

        // The test can fail: the quad is visible through the glass.
        let changed = (0..H)
            .flat_map(|y| (0..W).map(move |x| (x, y)))
            .filter(|&(x, y)| inside(glass_rect, x, y) && px(&out, x, y) != px(&glass_only, x, y))
            .count();
        assert!(changed > 100, "{name}: only {changed} pixels differ");
    }
    ctx.no_errors();
}

#[test]
fn unblurred_glass_over_a_quad_is_within_one_level_of_the_baked_backdrop() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 0.0, false);
    let zone = quad_bounds(BAND_QUAD);
    let (baked, _) = ctx.baked_backdrop(|pixels| paint_rect(pixels, zone, MAGENTA8));
    let reference = ctx.single_composite(&baked, &g);
    let layout = Layout::default()
        .with_glass(0, g.clone())
        .with_quad(-1, flat(BAND_QUAD, MAGENTA));
    let out = ctx.composite_layout(&layout);
    let max = max_diff(&out, &reference);
    eprintln!("quad under unblurred glass vs baked reference: max {max}");
    assert!(max <= 1, "max difference {max}");
    assert!(differing(&out, &ctx.composite_of(&[(0, g)])) > 0);
}

// ---------------------------------------------------------------------------------------
// Quads: order, visibility, opacity 0
// ---------------------------------------------------------------------------------------

#[test]
fn quads_draw_in_z_order_and_excluded_ones_draw_nothing() {
    let ctx = Ctx::new();
    let red = [1.0, 0.0, 0.0, 1.0];
    let green = [0.0, 1.0, 0.0, 1.0];
    let (mut scene, target) = ctx.composite_scene(&ctx.backdrop);
    let kind = |rect, colour| ItemKind::Quad(quad_of(&flat(rect, colour), None));
    let a = scene.insert(0, kind([100.0, 100.0, 60.0, 60.0], red));
    let b = scene.insert(0, kind([130.0, 130.0, 60.0, 60.0], green));
    let backdrop = |x, y| px(&ctx.pixels, x, y);

    // Equal z: insertion order, b over a.
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 110, 110), [255, 0, 0, 255]);
    assert_eq!(px(&out, 140, 140), [0, 255, 0, 255]);
    assert_eq!(px(&out, 180, 180), [0, 255, 0, 255]);
    assert_eq!(px(&out, 300, 300), backdrop(300, 300));

    // set_z keeps seq: a above b.
    scene.set_z(a, 5);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 140, 140), [255, 0, 0, 255]);

    // Hidden: gone, no plan entry.
    scene.set_visible(a, false);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 110, 110), backdrop(110, 110));
    assert_eq!(px(&out, 140, 140), [0, 255, 0, 255]);
    scene.set_visible(a, true);

    // Opacity 0 is excluded as well; half opacity blends.
    let mut q = quad_of(&flat([100.0, 100.0, 60.0, 60.0], red), None);
    q.opacity = 0.0;
    scene.set_quad(a, &q);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 110, 110), backdrop(110, 110));
    q.opacity = 0.5;
    scene.set_quad(a, &q);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    let (o, d) = (px(&out, 110, 110), backdrop(110, 110));
    assert!(o[0].abs_diff(((255 + u32::from(d[0])) / 2) as u8) <= 2);

    scene.remove(b);
    let out = ctx.draw_composite(&mut scene, &ctx.backdrop, &target);
    assert_eq!(px(&out, 180, 180), backdrop(180, 180));
    ctx.no_errors();
}

#[test]
fn content_with_no_effect_causes_no_dependency() {
    let ctx = Ctx::new();
    let g = glass([320, 180], 2.0, false);
    let layout = |opacity: f32| {
        let mut quad = flat(BAND_QUAD, MAGENTA);
        quad.opacity = opacity;
        Layout::default()
            .with_glass(0, g.clone())
            .with_quad(-1, quad)
    };
    // Opacity 0 and an empty rect: the plan is the lone glass: blur H, blur V, target.
    for quad in [
        QuadSpec {
            opacity: 0.0,
            ..flat(BAND_QUAD, MAGENTA)
        },
        flat([232.0, 150.0, 0.0, 40.0], MAGENTA),
    ] {
        let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
        Layout::default()
            .with_glass(0, g.clone())
            .with_quad(-1, quad)
            .populate(&ctx, &mut scene);
        assert!(scene.prepare(&ctx.gpu).unwrap());
        assert_eq!(scene.stats().dependent_glass, 0);
        assert!(!scene.stats().work_allocated);
        assert_eq!(scene.passes(), ["blur H #0", "blur V #0", "target"]);
    }
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    layout(1.0).populate(&ctx, &mut scene);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    assert_eq!(scene.stats().dependent_glass, 1);
    ctx.no_errors();
}

// ---------------------------------------------------------------------------------------
// The dock scene (test 15 reports its numbers through `layer_over_the_backdrop_equals_composite`)
// ---------------------------------------------------------------------------------------

#[test]
fn dock_scene_plans_one_dependent_glass_and_shares_icon_textures() {
    let ctx = Ctx::new();
    let layout = dock();
    let mut scene = ctx.layer_scene(&ctx.backdrop, [0, 0], [W, H]);
    layout.populate(&ctx, &mut scene);
    assert!(scene.prepare(&ctx.gpu).unwrap());
    let stats = scene.stats();
    // The button over the last icon depends on the panel and that icon.
    assert_eq!(stats.dependent_glass, 1);
    assert!(stats.work_region.is_some());
    assert_eq!(
        scene.passes(),
        [
            "blur H #0",
            "blur V #0",
            "work",
            "blur H #1",
            "blur V #1",
            "target"
        ]
    );
    // Panel, button: 2 blur chains of 2 textures, plus W; icons and the label need none.
    assert_eq!(stats.textures_created, 5);

    let layer = ctx.draw_layer(&mut scene, [W, H]);
    // Icons are drawn sharp above the panel: an opaque interior pixel is its texel, exactly.
    for (index, seed) in [(0u32, 0u32), (1, 1), (2, 2)] {
        let texels = icon(seed, 56);
        let (tx, ty) = (10u32, 40u32);
        let t = ((ty * 56 + tx) * 4) as usize;
        assert_eq!(texels[t + 3], 255);
        assert_eq!(
            px(&layer, 187 + 70 * index + tx, 140 + ty),
            [texels[t], texels[t + 1], texels[t + 2], 255],
            "icon {index}"
        );
    }
    assert!(layer_stats(&layer).opaque > 0);
    ctx.no_errors();
}
