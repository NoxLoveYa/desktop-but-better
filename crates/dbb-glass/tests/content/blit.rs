use dbb_glass::{content::quad_bounds, gpu::Rect};

use super::support::*;

fn backdrop_bgra(ctx: &Ctx, w: u32, h: u32) -> (wgpu::Texture, Vec<[u8; 4]>) {
    // Straight RGBA values per pixel; the alpha is 0 on purpose in places.
    let rgba: Vec<[u8; 4]> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            [
                (x * 6 + 1) as u8,
                (y * 7 + 2) as u8,
                ((x * y) % 256) as u8,
                if (x + y) % 3 == 0 { 0 } else { 200 },
            ]
        })
        .collect();
    let bgra: Vec<u8> = rgba.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
    let tex = ctx
        .gpu
        .backdrop_texture("bgra backdrop", w, h, wgpu::TextureFormat::Bgra8Unorm);
    ctx.gpu.queue.write_texture(
        tex.as_image_copy(),
        &bgra,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 4),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    (tex, rgba)
}

#[test]
fn blit_from_bgra_is_exact_with_alpha_255() {
    let ctx = Ctx::new();
    let (w, h) = (40u32, 30u32);
    let (tex, rgba) = backdrop_bgra(&ctx, w, h);
    let source = ctx.blit.bind(
        &ctx.gpu.device,
        &tex.create_view(&wgpu::TextureViewDescriptor::default()),
    );
    let garbage = wgpu::Color {
        r: 0.3,
        g: 0.9,
        b: 0.1,
        a: 0.5,
    };

    // Whole canvas, origin 0.
    let view = ctx.view([0, 0], [w, h]);
    let out = ctx.render([w, h], garbage, |pass| {
        assert!(ctx
            .blit
            .draw(pass, &view, &source, Rect { x: 0, y: 0, w, h }));
    });
    for y in 0..h {
        for x in 0..w {
            let p = rgba[(y * w + x) as usize];
            assert_eq!(px(&out, w, x, y), [p[0], p[1], p[2], 255], "pixel {x},{y}");
        }
    }

    // A smaller destination holding canvas pixels (10..26, 8..20), blitted through a
    // scissor of canvas (12..20, 9..15): only those pixels change, the rest keeps the clear.
    let view = ctx.view([10, 8], [16, 12]);
    let out = ctx.render([16, 12], wgpu::Color::TRANSPARENT, |pass| {
        assert!(ctx.blit.draw(
            pass,
            &view,
            &source,
            Rect {
                x: 12,
                y: 9,
                w: 8,
                h: 6
            }
        ));
    });
    for y in 0..12u32 {
        for x in 0..16u32 {
            let (cx, cy) = (x + 10, y + 8);
            let inside = (12..20).contains(&cx) && (9..15).contains(&cy);
            let want = if inside {
                let p = rgba[(cy * w + cx) as usize];
                [p[0], p[1], p[2], 255]
            } else {
                [0; 4]
            };
            assert_eq!(px(&out, 16, x, y), want, "pixel {x},{y}");
        }
    }

    // An RGBA8 source (a work texture) works through the same pipeline.
    let rgba_tex = ctx.gpu.upload_rgba8(
        "rgba source",
        &rgba.iter().flatten().copied().collect::<Vec<u8>>(),
        w,
        h,
    );
    let source = ctx.blit.bind(
        &ctx.gpu.device,
        &rgba_tex.create_view(&wgpu::TextureViewDescriptor::default()),
    );
    let view = ctx.view([0, 0], [w, h]);
    let out = ctx.render([w, h], garbage, |pass| {
        ctx.blit
            .draw(pass, &view, &source, Rect { x: 0, y: 0, w, h });
    });
    for (i, p) in rgba.iter().enumerate() {
        assert_eq!(out[i * 4..i * 4 + 4], [p[0], p[1], p[2], 255]);
    }
    ctx.no_errors();
}

#[test]
fn blit_then_quad_in_one_pass_shares_the_view_binding() {
    let ctx = Ctx::new();
    let (w, h) = (40u32, 30u32);
    let (tex, rgba) = backdrop_bgra(&ctx, w, h);
    let source = ctx.blit.bind(
        &ctx.gpu.device,
        &tex.create_view(&wgpu::TextureViewDescriptor::default()),
    );
    let view = ctx.view([0, 0], [w, h]);
    let q = solid([10.0, 10.0, 8.0, 8.0], 0.0, [1.0, 0.0, 1.0, 1.0]);
    let binding = ctx.content.quad_binding(&ctx.gpu.device, None);
    binding.write(&ctx.gpu.queue, &q);
    let out = ctx.render([w, h], wgpu::Color::TRANSPARENT, |pass| {
        ctx.blit
            .draw(pass, &view, &source, Rect { x: 0, y: 0, w, h });
        ctx.content.draw(pass, &view, &binding, quad_bounds(q.rect));
    });
    for y in 0..h {
        for x in 0..w {
            let want = if (10..18).contains(&x) && (10..18).contains(&y) {
                [255, 0, 255, 255]
            } else {
                let p = rgba[(y * w + x) as usize];
                [p[0], p[1], p[2], 255]
            };
            assert_eq!(px(&out, w, x, y), want, "pixel {x},{y}");
        }
    }
    ctx.no_errors();
}
