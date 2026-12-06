//! The check rows of a rendered demo scene: plan, idle, Layer against Composite, validity,
//! nothing outside the items, exact content above glass, and refraction below it.

use super::{
    art, centre_of,
    checks::{self, Expect, Report},
    layout::Layout,
    layout::Placed,
    render::{Ctx, Rendered},
    work_region, BADGE_INK, LAYER_MAX_LEVELS, LAYER_MEAN_LEVELS,
};
use crate::render;
/// Pixels that content above every glass item must show exactly: the opaque pixels of the
/// label image, and the inside of the badge disc (1.5 px away from its edge).
fn exact_pixels(placed: &Placed) -> Vec<Expect> {
    let mut out = Vec::new();
    if let Some(label) = placed.label {
        let image = art::label_rgba();
        for (i, px) in image.as_chunks::<4>().0.iter().enumerate() {
            if px[3] == 255 {
                out.push(Expect {
                    x: label.x + (i as u32 % label.w) as i32,
                    y: label.y + (i as u32 / label.w) as i32,
                    rgba: *px,
                });
            }
        }
    }
    if let Some(badge) = placed.badge {
        let r = badge.w / 2.0;
        let (cx, cy) = (badge.x + r, badge.y + badge.h / 2.0);
        let b = badge.pixel_bounds();
        for y in b.y..b.y + b.h as i32 {
            for x in b.x..b.x + b.w as i32 {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                if (dx * dx + dy * dy).sqrt() <= r - 1.5 {
                    out.push(Expect {
                        x,
                        y,
                        rgba: [BADGE_INK[0], BADGE_INK[1], BADGE_INK[2], 255],
                    });
                }
            }
        }
    }
    out
}

pub(super) fn check_scene(
    ctx: &Ctx<'_>,
    report: &mut Report,
    tag: &str,
    layout: Layout,
    expected_plan: (u32, u32),
    composite: &Rendered,
    layer: &Rendered,
) -> Result<(), String> {
    let placed = &composite.placed;
    let window = placed.window;
    println!(
        "\n{tag}: layer window {}x{} at ({}, {}), glass draw rect {}x{}",
        window.w, window.h, window.x, window.y, placed.glass_rect.w, placed.glass_rect.h
    );

    check_plan(report, tag, expected_plan, composite, layer);
    check_layer_vs_composite(ctx, report, tag, composite, layer);
    check_layer_validity(ctx, report, tag, composite, layer);
    check_exact_content(ctx, report, tag, composite, layer);

    if matches!(layout, Layout::QuadBelow) {
        check_refraction(ctx, report, tag, composite)?;
    }
    Ok(())
}

/// The plan: pass count and dependent glass, both modes, and nothing to redraw after.
fn check_plan(
    report: &mut Report,
    tag: &str,
    expected_plan: (u32, u32),
    composite: &Rendered,
    layer: &Rendered,
) {
    let facts = |r: &Rendered| (r.stats.passes, r.stats.dependent_glass);
    println!(
        "{tag}: composite passes {} dependent glass {} | layer passes {} dependent glass {} work region {}",
        composite.stats.passes,
        composite.stats.dependent_glass,
        layer.stats.passes,
        layer.stats.dependent_glass,
        work_region(&layer.stats)
    );
    report.row(
        tag,
        "plan",
        facts(composite) == expected_plan && facts(layer) == expected_plan,
        format!(
            "expected {} passes, {} dependent glass",
            expected_plan.0, expected_plan.1
        ),
    );
    report.row(
        tag,
        "idle (second prepare returns false)",
        composite.idle && layer.idle,
        "",
    );
}

/// Layer over the backdrop equals Composite (the design doc's test 15).
fn check_layer_vs_composite(
    ctx: &Ctx<'_>,
    report: &mut Report,
    tag: &str,
    composite: &Rendered,
    layer: &Rendered,
) {
    let window = composite.placed.window;
    let cpu = render::over_on_cpu(&layer.pixels, ctx.rgba, ctx.canvas[0], window);
    let d = render::diff_in_rect(&cpu, &composite.pixels, ctx.canvas[0], window);
    report.row(
        tag,
        "layer over backdrop (CPU) vs composite",
        d.max_abs <= LAYER_MAX_LEVELS && d.mean_abs <= LAYER_MEAN_LEVELS,
        format!(
            "mean {:.3}, max {} levels (band: mean <= {LAYER_MEAN_LEVELS}, max <= {LAYER_MAX_LEVELS})",
            d.mean_abs, d.max_abs
        ),
    );
}

/// Layer validity, and nothing drawn outside the items.
fn check_layer_validity(
    ctx: &Ctx<'_>,
    report: &mut Report,
    tag: &str,
    composite: &Rendered,
    layer: &Rendered,
) {
    let placed = &composite.placed;
    let window = placed.window;
    let canvas = ctx.canvas_rect();
    let stats = render::layer_stats(&layer.pixels);
    report.row(
        tag,
        "layer valid premultiplied",
        stats.invalid_premultiplied == 0 && stats.dirty_transparent == 0,
        format!(
            "rgb>alpha {}, dirty transparent {} (transparent {}, partial {}, opaque {})",
            stats.invalid_premultiplied,
            stats.dirty_transparent,
            stats.transparent,
            stats.partial,
            stats.opaque
        ),
    );
    let layer_outside = checks::layer_filled_outside(&layer.pixels, window, &placed.bounds);
    let composite_outside =
        checks::composite_changed_outside(&composite.pixels, ctx.rgba, canvas, &placed.bounds);
    report.row(
        tag,
        "nothing outside the items' bounds",
        layer_outside == 0 && composite_outside == 0,
        format!(
            "layer pixels filled {layer_outside}, composite pixels changed {composite_outside}"
        ),
    );
}

/// Content above every glass item is exact, in both modes.
fn check_exact_content(
    ctx: &Ctx<'_>,
    report: &mut Report,
    tag: &str,
    composite: &Rendered,
    layer: &Rendered,
) {
    let placed = &composite.placed;
    let window = placed.window;
    let expect = exact_pixels(placed);
    if !expect.is_empty() {
        let in_composite = checks::wrong_pixels(&composite.pixels, [0, 0], ctx.canvas[0], &expect);
        let in_layer = checks::wrong_pixels(&layer.pixels, [window.x, window.y], window.w, &expect);
        report.row(
            tag,
            "content above glass is exact",
            in_composite == 0 && in_layer == 0,
            format!(
                "{} pixels (label glyphs, badge disc): composite {in_composite} wrong, layer {in_layer} wrong",
                expect.len()
            ),
        );
    }
}

/// Content below glass is refracted: the scene equals the glass over a backdrop with the quad
/// baked in (`GlassRenderer`, 0 differing bytes), and differs from the glass over the plain
/// backdrop.
fn check_refraction(
    ctx: &Ctx<'_>,
    report: &mut Report,
    tag: &str,
    composite: &Rendered,
) -> Result<(), String> {
    let centre = centre_of(ctx.canvas);
    let hidden = ctx.composite(Layout::QuadBelow, |scene, placed| {
        scene.set_visible(placed.glass, false);
    })?;
    let baked = ctx.gpu.upload_rgba8(
        "baked backdrop",
        &hidden.pixels,
        ctx.canvas[0],
        ctx.canvas[1],
    );
    let (reference, _) = render::composite(ctx.gpu, &baked, centre, ctx.params, None);
    let wrong = checks::differing_bytes(&reference, &composite.pixels);
    report.row(
        tag,
        "content below glass is refracted: scene vs GlassRenderer over the baked backdrop",
        wrong == 0,
        format!("{wrong} differing bytes (want 0)"),
    );

    let (plain, rect) = render::composite(ctx.gpu, ctx.backdrop, centre, ctx.params, None);
    let d = render::diff_in_rect(&plain, &composite.pixels, ctx.canvas[0], rect);
    report.row(
        tag,
        "glass shows the quad: scene vs glass over the plain backdrop",
        d.mean_abs > 1.0,
        format!(
            "mean {:.2}, max {} levels inside the draw rect (want mean > 1)",
            d.mean_abs, d.max_abs
        ),
    );
    Ok(())
}
