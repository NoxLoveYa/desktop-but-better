use dbb_glass::{GlassItem, GlassParams, ItemKind};

use super::support::*;

// ---------------------------------------------------------------------------------------
// Test 11: a one-glass scene is GlassRenderer
// ---------------------------------------------------------------------------------------

#[test]
fn single_glass_scene_equals_glass_renderer_in_both_modes() {
    let ctx = Ctx::new();
    for (sigma, half_res) in [(0.0, false), (2.0, false), (2.0, true)] {
        let item = glass([320, 180], sigma, half_res);

        let reference = ctx.single_composite(&ctx.backdrop, &item);
        let scene = ctx.composite_of(&[(0, item.clone())]);
        assert_eq!(
            differing(&scene, &reference),
            0,
            "composite, sigma {sigma}, half-res {half_res}"
        );

        // Layer: a layer of the draw rect at the draw rect's own position.
        let (reference, rect) = ctx.single_layer(&item);
        let mut layer = ctx.layer_scene(&ctx.backdrop, [rect.x, rect.y], [rect.w, rect.h]);
        layer.insert(0, ItemKind::Glass(item.clone()));
        let out = ctx.draw_layer(&mut layer, [rect.w, rect.h]);
        assert_eq!(
            differing(&out, &reference),
            0,
            "layer, sigma {sigma}, half-res {half_res}"
        );
        // The plan is today's: no dependent glass, and no work texture.
        assert_eq!(layer.stats().dependent_glass, 0);
        assert!(!layer.stats().work_allocated);
        ctx.no_errors();
    }
}

#[test]
fn pass_sizes_describe_every_labelled_pass() {
    let ctx = Ctx::new();
    let item = glass([320, 180], 2.0, true);
    let rect = item.params.draw_rect(item.centre);
    let mut layer = ctx.layer_scene(&ctx.backdrop, [rect.x, rect.y], [rect.w, rect.h]);
    layer.insert(0, ItemKind::Glass(item));
    assert!(layer.prepare(&ctx.gpu).expect("prepare"));
    let sizes = layer.pass_sizes();
    assert_eq!(sizes.len(), layer.passes().len(), "one text per pass");
    // The blur is decimated by 2 (half-res): both passes say so, the last pass is the layer's own size.
    assert!(sizes[0].contains(" 1/2"), "{sizes:?}");
    assert!(sizes[1].contains(" 1/2"), "{sizes:?}");
    assert_eq!(
        sizes.last().map(String::as_str),
        Some(&*format!("{}x{}", rect.w, rect.h))
    );
    ctx.no_errors();
}

#[test]
fn quarter_resolution_scene_equals_glass_renderer_at_appearance_one() {
    let ctx = Ctx::new();
    let base = glass([320, 180], 2.0, false).params;
    // Appearance 1 resolves to the 1/4 chain (sigma 25 on this 200x100 glass); the pinned item
    // is the sigma 40 of a 400x160 glass, whose blur reach (pad 120) passes the canvas edge.
    let tinted = GlassItem {
        centre: [320, 180],
        params: GlassParams {
            appearance: 1.0,
            blur_scale: 1.0,
            blur_decimation: 0,
            ..base.clone()
        },
    };
    let pinned = GlassItem {
        centre: [320, 180],
        params: base.with_blur(40.0, 4),
    };
    for (name, item) in [("appearance 1", tinted), ("sigma 40, 1/4", pinned)] {
        let r = item.params.resolve();
        assert_eq!(r.decimation, 4, "{name}");
        assert!(r.chain_sigma_px() >= 25.0, "{name}: {}", r.chain_sigma_px());

        let reference = ctx.single_composite(&ctx.backdrop, &item);
        let scene = ctx.composite_of(&[(0, item.clone())]);
        assert_eq!(differing(&scene, &reference), 0, "composite, {name}");

        let (reference, rect) = ctx.single_layer(&item);
        let mut layer = ctx.layer_scene(&ctx.backdrop, [rect.x, rect.y], [rect.w, rect.h]);
        layer.insert(0, ItemKind::Glass(item.clone()));
        let out = ctx.draw_layer(&mut layer, [rect.w, rect.h]);
        assert_eq!(differing(&out, &reference), 0, "layer, {name}");

        // The test can fail: the same glass without its blur is a different image.
        let unblurred = GlassItem {
            centre: item.centre,
            params: GlassParams {
                blur_scale: 0.0,
                ..item.params.clone()
            },
        };
        assert!(differing(&scene, &ctx.composite_of(&[(0, unblurred)])) > 0);
        ctx.no_errors();
    }
}

#[test]
fn glass_at_the_canvas_edge_equals_glass_renderer() {
    let ctx = Ctx::new();
    // Draw rect flush with the top-left and with the bottom-right corner.
    let rect = glass([0, 0], 2.0, false).params.draw_rect([0, 0]);
    let (half_w, half_h) = ((rect.w / 2) as i32, (rect.h / 2) as i32);
    for centre in [[half_w, half_h], [W as i32 - half_w, H as i32 - half_h]] {
        let item = glass(centre, 2.0, false);
        let reference = ctx.single_composite(&ctx.backdrop, &item);
        assert_eq!(differing(&ctx.composite_of(&[(0, item)]), &reference), 0);
    }
}

// ---------------------------------------------------------------------------------------
// Look: the film around the glass, and the glass opacity
// ---------------------------------------------------------------------------------------

#[test]
fn the_dark_line_and_shadow_are_black_film_outside_the_shape() {
    let ctx = Ctx::new();
    let item = glass([320, 180], 2.0, false);
    let margin = item.params.resolve().margin;
    let (layer, rect) = ctx.single_layer(&item);
    // 200x100 glass: shadow radius 9 px + offset 2 px.
    assert_eq!(margin, 11);
    let [mid_x, below] = [rect.w / 2, margin + 100];
    let at = |data: &[u8], x: u32, y: u32| {
        let i = ((y * rect.w + x) * 4) as usize;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    };
    // Three px below the bottom edge: dark line tail plus shadow, premultiplied black.
    let film = at(&layer, mid_x, below + 2);
    assert_eq!(film[..3], [0, 0, 0]);
    assert!((1..=40).contains(&film[3]), "film alpha {}", film[3]);
    // The shadow is gone before the draw rect ends.
    assert!(at(&layer, mid_x, rect.h - 1)[3] <= 1);
    let stats = layer_stats(&layer);
    assert_eq!(
        (stats.invalid_premultiplied, stats.dirty_transparent),
        (0, 0)
    );

    // Without the dark line and the shadow nothing is drawn outside the shape, and the draw
    // rect shrinks to the margin_px minimum (4 px).
    let mut plain = item.clone();
    plain.params.edge_dark = 0.0;
    plain.params.shadow_opacity = 0.0;
    let (layer, plain_rect) = ctx.single_layer(&plain);
    assert_eq!((plain_rect.w, plain_rect.h), (208, 108));
    let i = (((4 + 100 + 2) * plain_rect.w + plain_rect.w / 2) * 4) as usize;
    assert_eq!(layer[i..i + 4], [0, 0, 0, 0]);
}

#[test]
fn glass_opacity_scales_the_whole_premultiplied_output() {
    let ctx = Ctx::new();
    let item = glass([320, 180], 2.0, false);
    assert_eq!(item.params.opacity, 1.0);
    let (full, _) = ctx.single_layer(&item);

    let mut half = item.clone();
    half.params.opacity = 0.5;
    let (half_layer, _) = ctx.single_layer(&half);
    // Glass and film alike: every channel, alpha included, is half (within rounding).
    for (f, h) in full.iter().zip(&half_layer) {
        assert!(
            h.abs_diff((f32::from(*f) * 0.5).round() as u8) <= 1,
            "{f} -> {h}"
        );
    }
    assert!(layer_stats(&half_layer).invalid_premultiplied == 0);

    let mut gone = item.clone();
    gone.params.opacity = 0.0;
    let (none, _) = ctx.single_layer(&gone);
    assert!(none.iter().all(|&c| c == 0));
}

#[test]
fn a_rim_power_of_zero_or_less_does_not_turn_the_glass_black() {
    let ctx = Ctx::new();
    let item = glass([320, 180], 2.0, false);
    let (reference, rect) = ctx.single_layer(&item);
    let at = |data: &[u8], x: u32, y: u32| {
        let i = ((y * rect.w + x) * 4) as usize;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    };
    let centre = at(&reference, rect.w / 2, rect.h / 2);
    assert!(
        centre[3] == 255 && centre[..3].iter().all(|&c| c > 100),
        "{centre:?}"
    );
    // `pow(0, 0)` was NaN, which `saturate` turned into a black body.
    for power in [0.0, -1.0, f32::NAN] {
        let mut zero = item.clone();
        zero.params.rim_power = power;
        let (layer, _) = ctx.single_layer(&zero);
        let got = at(&layer, rect.w / 2, rect.h / 2);
        assert!(
            got.iter().zip(&centre).all(|(a, b)| a.abs_diff(*b) <= 1),
            "rim_power {power}: centre {got:?} against {centre:?}"
        );
        let stats = layer_stats(&layer);
        assert_eq!(
            (stats.invalid_premultiplied, stats.dirty_transparent),
            (0, 0)
        );
    }
    ctx.no_errors();
}
