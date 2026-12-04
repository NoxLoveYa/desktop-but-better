//! GPU tests of the content primitives (test 20 of docs/glass-layers.md): quads and the
//! blit, drawn straight through `content::*` into small targets and read back.
//!
//! They fail when `Gpu::new` finds no adapter, because they must run on the owner's
//! machine. Every test also requires `gpu.error_count() == 0`.

use glass_shader::{
    content::{
        premultiply_rgba8, quad_bounds, Alpha, BlitPipeline, ContentImage, ContentPipeline, Fill,
        ImageError, QuadParams, View, ViewBinding,
    },
    gpu::{Gpu, Rect},
};

struct Ctx {
    gpu: Gpu,
    content: ContentPipeline,
    blit: BlitPipeline,
}

impl Ctx {
    fn new() -> Self {
        let gpu = Gpu::new(wgpu::Backends::PRIMARY).expect("these tests need a GPU adapter");
        let content = ContentPipeline::new(&gpu.device, &gpu.queue);
        let blit = BlitPipeline::new(&gpu.device, &content);
        Self { gpu, content, blit }
    }

    fn view(&self, origin: [i32; 2], size: [u32; 2]) -> ViewBinding {
        ViewBinding::new(&self.content, &self.gpu.device, View { origin, size })
    }

    /// Clears a `size` target to `clear`, runs `draw` in one render pass and reads it back.
    fn render(
        &self,
        size: [u32; 2],
        clear: wgpu::Color,
        draw: impl FnOnce(&mut wgpu::RenderPass<'_>),
    ) -> Vec<u8> {
        let target = self.gpu.target("test target", size[0], size[1]);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("test pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            draw(&mut pass);
        }
        self.gpu.queue.submit([encoder.finish()]);
        self.gpu.read_rgba8(&target)
    }

    /// Draws one quad (no image unless given) into a transparent `size` target at canvas
    /// origin 0.
    fn quad(&self, size: [u32; 2], params: QuadParams, image: Option<&ContentImage>) -> Vec<u8> {
        let view = self.view([0, 0], size);
        let binding = self.content.quad_binding(&self.gpu.device, image);
        binding.write(&self.gpu.queue, &params);
        self.render(size, wgpu::Color::TRANSPARENT, |pass| {
            self.content
                .draw(pass, &view, &binding, quad_bounds(params.rect));
        })
    }

    fn no_errors(&self) {
        self.gpu.wait();
        assert_eq!(self.gpu.error_count(), 0, "wgpu reported errors");
    }
}

fn px(data: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [data[i], data[i + 1], data[i + 2], data[i + 3]]
}

fn solid(rect: [f32; 4], radius: f32, colour: [f32; 4]) -> QuadParams {
    QuadParams {
        rect,
        corner_radius_px: radius,
        fill: Fill::Solid(colour),
        opacity: 1.0,
    }
}

fn near(a: u8, b: u8, tol: u8) -> bool {
    a.abs_diff(b) <= tol
}

const WHITE: [f32; 4] = [1.0; 4];

#[test]
fn solid_rect_is_exact_inside_and_clear_outside() {
    let ctx = Ctx::new();
    let w = 64;
    // k / 255 colours survive the f32 -> unorm conversion exactly.
    let colour = [51.0 / 255.0, 102.0 / 255.0, 204.0 / 255.0, 1.0];
    let out = ctx.quad([w, 48], solid([8.0, 6.0, 40.0, 30.0], 0.0, colour), None);
    for y in 0..48 {
        for x in 0..w {
            let inside = (8..48).contains(&x) && (6..36).contains(&y);
            let want = if inside { [51, 102, 204, 255] } else { [0; 4] };
            assert_eq!(px(&out, w, x, y), want, "pixel {x},{y}");
        }
    }
    ctx.no_errors();
}

#[test]
fn opacity_and_straight_colour_alpha_premultiply() {
    let ctx = Ctx::new();
    let w = 16;
    // Straight (1, 0.5, 0, 0.5) at opacity 0.5: premultiplied (0.25, 0.125, 0, 0.25).
    let mut q = solid([0.0, 0.0, 16.0, 16.0], 0.0, [1.0, 0.5, 0.0, 0.5]);
    q.opacity = 0.5;
    let out = ctx.quad([w, 16], q, None);
    let p = px(&out, w, 8, 8);
    assert!(near(p[0], 64, 1) && near(p[1], 32, 1) && p[2] == 0 && near(p[3], 64, 1));
    assert!(
        p[0] <= p[3] && p[1] <= p[3],
        "rgb must not exceed alpha: {p:?}"
    );

    // Opacity 0 draws nothing.
    q.opacity = 0.0;
    let out = ctx.quad([w, 16], q, None);
    assert!(out.iter().all(|&b| b == 0));

    // Src-over onto an existing colour: out = src + dst * (1 - src.a).
    let q = solid([0.0, 0.0, 16.0, 16.0], 0.0, [0.0, 0.0, 1.0, 0.5]);
    let view = ctx.view([0, 0], [w, 16]);
    let binding = ctx.content.quad_binding(&ctx.gpu.device, None);
    binding.write(&ctx.gpu.queue, &q);
    let out = ctx.render(
        [w, 16],
        wgpu::Color {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        },
        |pass| {
            ctx.content.draw(pass, &view, &binding, quad_bounds(q.rect));
        },
    );
    let p = px(&out, w, 4, 4);
    assert!(
        near(p[0], 128, 1) && near(p[1], 128, 1) && near(p[2], 255, 1) && p[3] == 255,
        "{p:?}"
    );
    ctx.no_errors();
}

#[test]
fn a_rect_without_area_draws_nothing_even_when_the_scissor_covers_it() {
    let ctx = Ctx::new();
    let size = [16u32, 8];
    let whole = Rect {
        x: 0,
        y: 0,
        w: size[0],
        h: size[1],
    };
    // Zero or negative size, at fractional positions: the distance formula alone would give
    // 50 % coverage on the pixel column or row through the rect.
    for rect in [
        [4.5, 0.0, 0.0, 8.0],
        [4.0, 3.5, 6.0, 0.0],
        [4.5, 0.0, -2.0, 8.0],
        [4.0, 0.0, 6.0, -1.0],
        [f32::NAN, 0.0, 6.0, 8.0],
        [4.0, 0.0, f32::INFINITY, 8.0],
    ] {
        let params = solid(rect, 0.0, WHITE);
        assert_eq!(quad_bounds(rect).w, 0, "{rect:?}: bounds are empty");
        let view = ctx.view([0, 0], size);
        let binding = ctx.content.quad_binding(&ctx.gpu.device, None);
        binding.write(&ctx.gpu.queue, &params);
        // The scissor is the whole target, as if the CPU had not skipped the quad.
        let out = ctx.render(size, wgpu::Color::TRANSPARENT, |pass| {
            ctx.content.draw(pass, &view, &binding, whole);
        });
        assert!(out.iter().all(|&b| b == 0), "{rect:?} drew something");
    }
    ctx.no_errors();
}

#[test]
fn fractional_edge_has_partial_coverage() {
    let ctx = Ctx::new();
    let w = 16;
    // Left edge at x = 4.5: column 4 is half covered, column 5 onwards full.
    let out = ctx.quad([w, 8], solid([4.5, 0.0, 6.0, 8.0], 0.0, WHITE), None);
    assert_eq!(px(&out, w, 3, 4), [0; 4]);
    let half = px(&out, w, 4, 4);
    assert!(near(half[3], 128, 1) && near(half[0], 128, 1), "{half:?}");
    assert_eq!(px(&out, w, 5, 4), [255; 4]);
    // Right edge at 10.5: column 10 half covered, column 11 empty.
    let half = px(&out, w, 10, 4);
    assert!(near(half[3], 128, 1), "{half:?}");
    assert_eq!(px(&out, w, 11, 4), [0; 4]);
    ctx.no_errors();
}

#[test]
fn rounded_corner_coverage_is_monotonic() {
    let ctx = Ctx::new();
    let size = 48u32;
    let (x0, y0, side) = (4u32, 4u32, 40u32);
    let rect = [x0 as f32, y0 as f32, side as f32, side as f32];
    let alpha = |out: &[u8], x: u32, y: u32| px(out, size, x, y)[3];

    let r16 = ctx.quad([size, size], solid(rect, 16.0, WHITE), None);

    // The corner pixel is outside the arc, the middle is solid.
    assert_eq!(alpha(&r16, x0, y0), 0);
    assert_eq!(alpha(&r16, x0 + 20, y0 + 20), 255);

    // Going inwards from the corner never decreases: along the diagonal, and along every
    // row and column of the corner square.
    for i in 0..15 {
        assert!(alpha(&r16, x0 + i, y0 + i) <= alpha(&r16, x0 + i + 1, y0 + i + 1));
    }
    for a in 0..16 {
        for b in 0..16 {
            assert!(
                alpha(&r16, x0 + b, y0 + a) <= alpha(&r16, x0 + b + 1, y0 + a),
                "row {a}"
            );
            assert!(
                alpha(&r16, x0 + a, y0 + b) <= alpha(&r16, x0 + a, y0 + b + 1),
                "column {a}"
            );
        }
    }
    // The curve is visible: at least a few partially covered pixels.
    let partial = (0..16)
        .flat_map(|a| (0..16).map(move |b| (a, b)))
        .filter(|&(a, b)| (1..255).contains(&alpha(&r16, x0 + a, y0 + b)))
        .count();
    assert!(partial >= 8, "only {partial} anti-aliased pixels");

    // All four corners mirror each other exactly.
    let last = side - 1;
    for a in 0..16 {
        for b in 0..16 {
            let tl = alpha(&r16, x0 + a, y0 + b);
            assert_eq!(tl, alpha(&r16, x0 + last - a, y0 + b), "top right {a},{b}");
            assert_eq!(
                tl,
                alpha(&r16, x0 + a, y0 + last - b),
                "bottom left {a},{b}"
            );
            assert_eq!(
                tl,
                alpha(&r16, x0 + last - a, y0 + last - b),
                "bottom right {a},{b}"
            );
        }
    }

    // A bigger radius never covers more than a smaller one.
    let r8 = ctx.quad([size, size], solid(rect, 8.0, WHITE), None);
    let r0 = ctx.quad([size, size], solid(rect, 0.0, WHITE), None);
    for i in 0..r16.len() / 4 {
        let (a16, a8, a0) = (r16[i * 4 + 3], r8[i * 4 + 3], r0[i * 4 + 3]);
        assert!(a16 <= a8 && a8 <= a0, "pixel {i}: {a16} {a8} {a0}");
    }

    // A radius beyond half the side is clamped: the shape is a circle, like radius 20.
    let huge = ctx.quad([size, size], solid(rect, 1000.0, WHITE), None);
    let half = ctx.quad([size, size], solid(rect, 20.0, WHITE), None);
    assert_eq!(huge, half);
    ctx.no_errors();
}

#[test]
fn gradient_ends_are_within_one_level_of_the_colours() {
    let ctx = Ctx::new();
    let w = 64u32;
    // The axis runs between the centres of the first and last pixel column.
    let q = QuadParams {
        rect: [0.0, 0.0, w as f32, 8.0],
        corner_radius_px: 0.0,
        fill: Fill::Linear {
            from: [1.0, 0.0, 0.0, 1.0],
            to: [0.0, 0.0, 1.0, 1.0],
            start: [0.5, 0.0],
            end: [w as f32 - 0.5, 0.0],
        },
        opacity: 1.0,
    };
    let out = ctx.quad([w, 8], q, None);
    let first = px(&out, w, 0, 4);
    let last = px(&out, w, w - 1, 4);
    assert!(
        near(first[0], 255, 1) && near(first[1], 0, 1) && near(first[2], 0, 1) && first[3] == 255,
        "{first:?}"
    );
    assert!(
        near(last[0], 0, 1) && near(last[1], 0, 1) && near(last[2], 255, 1) && last[3] == 255,
        "{last:?}"
    );
    for x in 0..w - 1 {
        let (a, b) = (px(&out, w, x, 4), px(&out, w, x + 1, 4));
        assert!(a[0] >= b[0] && a[2] <= b[2], "not monotonic at {x}");
    }
    // The middle is a mix.
    let mid = px(&out, w, w / 2, 4);
    assert!(near(mid[0], 128, 5) && near(mid[2], 128, 5), "{mid:?}");

    // A gradient of alpha is interpolated premultiplied: rgb never exceeds alpha.
    let q = QuadParams {
        fill: Fill::Linear {
            from: [1.0, 1.0, 1.0, 0.0],
            to: [1.0, 1.0, 1.0, 1.0],
            start: [0.5, 0.0],
            end: [w as f32 - 0.5, 0.0],
        },
        ..q
    };
    let out = ctx.quad([w, 8], q, None);
    assert!(near(px(&out, w, 0, 4)[3], 0, 1));
    assert!(near(px(&out, w, w - 1, 4)[3], 255, 1));
    for x in 0..w {
        let p = px(&out, w, x, 4);
        assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3], "{p:?} at {x}");
    }

    // A vertical axis: constant along x.
    let q = QuadParams {
        fill: Fill::Linear {
            from: [0.0, 0.0, 0.0, 1.0],
            to: [1.0, 1.0, 1.0, 1.0],
            start: [0.0, 0.5],
            end: [0.0, 7.5],
        },
        ..q
    };
    let out = ctx.quad([w, 8], q, None);
    assert_eq!(px(&out, w, 3, 4), px(&out, w, 60, 4));
    assert!(near(px(&out, w, 3, 0)[0], 0, 1) && near(px(&out, w, 3, 7)[0], 255, 1));
    ctx.no_errors();
}

fn test_image() -> (Vec<u8>, u32, u32) {
    let (w, h) = (6u32, 4u32);
    let mut rgba = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let a = [255, 200, 128, 77, 10, 0][((x + y) % 6) as usize];
            rgba.extend_from_slice(&[
                (x * 40 + 15) as u8,
                (y * 60 + 30) as u8,
                (255 - x * 30) as u8,
                a,
            ]);
        }
    }
    (rgba, w, h)
}

fn reference_premultiply(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let a = f64::from(p[3]) / 255.0;
            [
                (f64::from(p[0]) * a).round() as u8,
                (f64::from(p[1]) * a).round() as u8,
                (f64::from(p[2]) * a).round() as u8,
                p[3],
            ]
        })
        .collect()
}

#[test]
fn straight_alpha_upload_equals_cpu_premultiplication() {
    let ctx = Ctx::new();
    let (rgba, w, h) = test_image();
    let expected = reference_premultiply(&rgba);
    assert_eq!(premultiply_rgba8(&rgba), expected);

    let straight = ContentImage::new(
        &ctx.gpu.device,
        &ctx.gpu.queue,
        "straight",
        &rgba,
        w,
        h,
        Alpha::Straight,
    )
    .unwrap();
    assert_eq!(straight.size(), [w, h]);
    assert_eq!(ctx.gpu.read_rgba8(straight.texture()), expected);

    // Premultiplied input is stored untouched.
    let premult = ContentImage::new(
        &ctx.gpu.device,
        &ctx.gpu.queue,
        "premult",
        &expected,
        w,
        h,
        Alpha::Premultiplied,
    )
    .unwrap();
    assert_eq!(ctx.gpu.read_rgba8(premult.texture()), expected);

    // Drawn unscaled at an integer position with a white fill, the quad reproduces the
    // texels exactly (src-over onto transparent is the source).
    let out = ctx.quad(
        [16, 12],
        solid([5.0, 3.0, w as f32, h as f32], 0.0, WHITE),
        Some(&straight),
    );
    for y in 0..12u32 {
        for x in 0..16u32 {
            let inside = (5..5 + w).contains(&x) && (3..3 + h).contains(&y);
            let want = if inside {
                let i = (((y - 3) * w + (x - 5)) * 4) as usize;
                [
                    expected[i],
                    expected[i + 1],
                    expected[i + 2],
                    expected[i + 3],
                ]
            } else {
                [0; 4]
            };
            assert_eq!(px(&out, 16, x, y), want, "pixel {x},{y}");
        }
    }
    ctx.no_errors();
}

#[test]
fn image_tint_opacity_and_rounded_clip() {
    let ctx = Ctx::new();
    // Opaque 8x8 image: mid grey (128).
    let rgba: Vec<u8> = (0..64).flat_map(|_| [128, 128, 128, 255]).collect();
    let img = ContentImage::new(
        &ctx.gpu.device,
        &ctx.gpu.queue,
        "grey",
        &rgba,
        8,
        8,
        Alpha::Straight,
    )
    .unwrap();

    // Tint red at opacity 0.5: grey * red * 0.5 premultiplied = (64, 0, 0, 128).
    let mut q = solid([0.0, 0.0, 8.0, 8.0], 0.0, [1.0, 0.0, 0.0, 1.0]);
    q.opacity = 0.5;
    let out = ctx.quad([8, 8], q, Some(&img));
    let p = px(&out, 8, 4, 4);
    assert!(
        near(p[0], 64, 1) && p[1] == 0 && p[2] == 0 && near(p[3], 128, 1),
        "{p:?}"
    );

    // The rounded clip also rounds the image: the corner pixel is empty.
    let out = ctx.quad([8, 8], solid([0.0, 0.0, 8.0, 8.0], 4.0, WHITE), Some(&img));
    assert_eq!(px(&out, 8, 0, 0), [0; 4]);
    assert_eq!(px(&out, 8, 4, 4), [128, 128, 128, 255]);

    // The image scaled up still reads as grey everywhere inside.
    let out = ctx.quad(
        [40, 40],
        solid([4.0, 4.0, 32.0, 32.0], 0.0, WHITE),
        Some(&img),
    );
    assert_eq!(px(&out, 40, 20, 20), [128, 128, 128, 255]);

    // Swapping the image on a binding: none -> image -> none.
    let view = ctx.view([0, 0], [8, 8]);
    let q = solid([0.0, 0.0, 8.0, 8.0], 0.0, WHITE);
    let mut binding = ctx.content.quad_binding(&ctx.gpu.device, None);
    assert!(!binding.has_image());
    for (image, want) in [(Some(&img), [128u8, 128, 128, 255]), (None, [255; 4])] {
        binding.set_image(&ctx.content, &ctx.gpu.device, image);
        binding.write(&ctx.gpu.queue, &q);
        assert_eq!(binding.has_image(), image.is_some());
        let out = ctx.render([8, 8], wgpu::Color::TRANSPARENT, |pass| {
            ctx.content.draw(pass, &view, &binding, quad_bounds(q.rect));
        });
        assert_eq!(px(&out, 8, 4, 4), want);
    }

    // Bad buffers are errors, not wgpu failures.
    let device = &ctx.gpu.device;
    let queue = &ctx.gpu.queue;
    assert_eq!(
        ContentImage::new(device, queue, "bad", &[0; 15], 2, 2, Alpha::Straight).err(),
        Some(ImageError::WrongLength {
            expected: 16,
            got: 15
        })
    );
    assert_eq!(
        ContentImage::new(device, queue, "bad", &[], 0, 2, Alpha::Straight).err(),
        Some(ImageError::Empty)
    );
    ctx.no_errors();
}

#[test]
fn quads_are_clipped_by_the_destination_and_by_origin() {
    let ctx = Ctx::new();

    // A quad that sticks out on every side of a 16x16 target: fills it, no error.
    let out = ctx.quad(
        [16, 16],
        solid([-10.0, -10.0, 100.0, 100.0], 0.0, WHITE),
        None,
    );
    assert!(out.as_chunks::<4>().0.iter().all(|p| *p == [255; 4]));

    // A target that holds canvas pixels (20..36, 10..26): a quad over canvas (30..50, 5..18)
    // covers target x 10..16, y 0..8; nothing else.
    let q = solid([30.0, 5.0, 20.0, 13.0], 0.0, WHITE);
    let view = ctx.view([20, 10], [16, 16]);
    let binding = ctx.content.quad_binding(&ctx.gpu.device, None);
    binding.write(&ctx.gpu.queue, &q);
    let out = ctx.render([16, 16], wgpu::Color::TRANSPARENT, |pass| {
        assert!(ctx.content.draw(pass, &view, &binding, quad_bounds(q.rect)));
    });
    for y in 0..16u32 {
        for x in 0..16u32 {
            let want = if x >= 10 && y < 8 { [255; 4] } else { [0; 4] };
            assert_eq!(px(&out, 16, x, y), want, "pixel {x},{y}");
        }
    }

    // Entirely outside the destination: nothing recorded, nothing drawn.
    let out = ctx.render([16, 16], wgpu::Color::TRANSPARENT, |pass| {
        assert!(!ctx.content.draw(
            pass,
            &view,
            &binding,
            Rect {
                x: 0,
                y: 0,
                w: 5,
                h: 5
            }
        ));
        assert!(!ctx.content.draw(
            pass,
            &view,
            &binding,
            Rect {
                x: 40,
                y: 10,
                w: 5,
                h: 5
            }
        ));
    });
    assert!(out.iter().all(|&b| b == 0));

    // set_view moves the destination; the same bounds now land elsewhere.
    let mut view = view;
    view.set_view(
        &ctx.gpu.queue,
        View {
            origin: [30, 5],
            size: [16, 16],
        },
    );
    let out = ctx.render([16, 16], wgpu::Color::TRANSPARENT, |pass| {
        ctx.content.draw(pass, &view, &binding, quad_bounds(q.rect));
    });
    assert_eq!(px(&out, 16, 0, 0), [255; 4]);
    assert_eq!(px(&out, 16, 15, 12), [255; 4]);
    assert_eq!(px(&out, 16, 15, 13), [0; 4]);
    ctx.no_errors();
}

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
