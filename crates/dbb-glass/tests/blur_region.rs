//! GPU tests of `BlurChain::set_region`: a move or a resize within the reserve rewrites
//! uniforms only (no buffer, texture or bind group is created) and blurs exactly what a chain
//! built for the new region blurs; a region beyond the reserve reallocates once.
//!
//! They fail when `Gpu::new` finds no adapter, because they must run on the owner's
//! machine. Every test also requires `gpu.error_count() == 0`.

use dbb_glass::{
    blur::{BlurChain, BlurPipeline, RegionUpdate},
    Gpu, Rect,
};

const SIZE: u32 = 512;

/// A pseudo-random opaque backdrop: every region blurs to something different.
fn backdrop(gpu: &Gpu) -> wgpu::Texture {
    let mut state = 0x2545_f491u32;
    let rgba: Vec<u8> = (0..SIZE * SIZE * 4)
        .map(|i| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            if i % 4 == 3 {
                255
            } else {
                (state >> 24) as u8
            }
        })
        .collect();
    gpu.upload_rgba8("region test backdrop", &rgba, SIZE, SIZE)
}

fn region(x: i32, y: i32, w: u32, h: u32) -> Rect {
    Rect { x, y, w, h }
}

/// The chain's output as pixels, size of the output texture.
fn render(gpu: &Gpu, chain: &BlurChain) -> (Vec<u8>, [u32; 2]) {
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    chain.encode(&mut encoder, None);
    gpu.queue.submit([encoder.finish()]);
    let out = chain.output();
    (gpu.read_rgba8(out), [out.width(), out.height()])
}

/// The top-left `w x h` pixels of an image `width` wide.
fn crop(data: &[u8], width: u32, w: u32, h: u32) -> Vec<u8> {
    (0..h)
        .flat_map(|y| {
            let start = (y * width * 4) as usize;
            data[start..start + (w * 4) as usize].iter().copied()
        })
        .collect()
}

/// The blurred region of `chain`, in output pixels (the region divided by the decimation).
fn blurred(gpu: &Gpu, chain: &BlurChain, decimation: u32) -> Vec<u8> {
    let (out, size) = render(gpu, chain);
    crop(
        &out,
        size[0],
        chain.region.w / decimation,
        chain.region.h / decimation,
    )
}

fn fresh(
    gpu: &Gpu,
    shared: &BlurPipeline,
    backdrop: &wgpu::Texture,
    region: Rect,
    sigma: f32,
    decimation: u32,
) -> BlurChain {
    BlurChain::with_pipeline(gpu, shared, backdrop, region, sigma, decimation)
}

/// Equal images, or a short description of the first difference (a failed `assert_eq!` on
/// pixel vectors prints every byte).
fn same(a: &[u8], b: &[u8], width: u32) -> Result<(), String> {
    if a.len() != b.len() {
        return Err(format!("sizes differ: {} and {} bytes", a.len(), b.len()));
    }
    let count = a.iter().zip(b).filter(|(x, y)| x != y).count();
    match a.iter().zip(b).position(|(x, y)| x != y) {
        None => Ok(()),
        Some(at) => {
            let px = at / 4;
            Err(format!(
                "{count} bytes differ, first at pixel {},{} ({} vs {})",
                px as u32 % width,
                px as u32 / width,
                a[at],
                b[at]
            ))
        }
    }
}

/// A resized chain samples its source with uvs scaled by the reserve's texture size, which
/// rounds differently from a fresh chain's in the last float bit: a few pixels end one 8-bit
/// level apart, never more.
fn near(a: &[u8], b: &[u8], width: u32) -> Result<(), String> {
    assert_eq!(a.len(), b.len(), "sizes differ");
    let worst = a
        .iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0);
    let count = a.iter().zip(b).filter(|(x, y)| x != y).count();
    if worst > 1 || count * 500 > a.len() {
        return same(a, b, width).and(Err(format!("worst {worst}, {count} bytes")));
    }
    Ok(())
}

fn finish(gpu: &Gpu) {
    gpu.wait();
    assert_eq!(gpu.error_count(), 0, "wgpu reported errors");
}

/// (sigma, decimation): every pass layout (two passes, and three with the downsample).
const CASES: [(f32, u32); 4] = [(6.0, 1), (6.0, 2), (12.0, 4), (24.0, 8)];

#[test]
fn a_move_of_the_same_size_allocates_nothing_and_matches_a_fresh_chain() {
    let gpu = Gpu::new(wgpu::Backends::PRIMARY).expect("these tests need a GPU adapter");
    let shared = BlurPipeline::new(&gpu.device);
    let backdrop = backdrop(&gpu);
    for (sigma, d) in CASES {
        let mut chain = fresh(&gpu, &shared, &backdrop, region(100, 90, 160, 96), sigma, d);
        let before = chain.allocations();
        assert_eq!(
            before,
            3 * chain.texture_count(),
            "d {d}: a buffer, texture and bind group per pass"
        );
        // Moves in both axes, one pixel, and one that is not a multiple of the decimation.
        for (x, y) in [(180, 210), (181, 210), (100, 90), (183, 217)] {
            let at = region(x, y, 160, 96);
            let update = chain.set_region(&gpu, at);
            assert_eq!(update, RegionUpdate::Moved, "d {d} at {x},{y}");
            assert_eq!(chain.allocations(), before, "d {d} at {x},{y}");
            let reference = fresh(&gpu, &shared, &backdrop, at, sigma, d);
            assert_eq!(
                chain.output_region(),
                reference.output_region(),
                "d {d} at {x},{y}"
            );
            let (a, b) = (render(&gpu, &chain), render(&gpu, &reference));
            assert_eq!(a.1, b.1);
            same(&a.0, &b.0, a.1[0])
                .unwrap_or_else(|e| panic!("d {d} at {x},{y}: moved vs fresh: {e}"));
        }
        assert_eq!(
            chain.set_region(&gpu, region(183, 217, 160, 96)),
            RegionUpdate::Unchanged
        );
    }
    finish(&gpu);
}

#[test]
fn a_resize_within_the_reserve_reuses_the_textures() {
    let gpu = Gpu::new(wgpu::Backends::PRIMARY).expect("these tests need a GPU adapter");
    let shared = BlurPipeline::new(&gpu.device);
    let backdrop = backdrop(&gpu);
    for (sigma, d) in CASES {
        let reserve = [240, 160];
        let mut chain = BlurChain::with_reserve(
            &gpu,
            &shared,
            &backdrop,
            region(60, 70, 144, 80),
            reserve,
            sigma,
            d,
        );
        let before = chain.allocations();
        let texture = chain.output().clone();
        assert_eq!(chain.reserve(), reserve);
        assert_eq!([texture.width(), texture.height()], [240 / d, 160 / d]);
        // The glass shader divides by what the texture spans, not by the region.
        assert_eq!(chain.output_region(), region(60, 70, 240, 160));

        // Odd sizes (not multiples of the decimation) are rounded up like a fresh chain's.
        for at in [
            region(60, 70, 240, 160),
            region(120, 130, 157, 91),
            region(50, 200, 100, 60),
            region(130, 40, 240, 160),
            region(60, 70, 144, 80),
        ] {
            let update = chain.set_region(&gpu, at);
            assert_ne!(update, RegionUpdate::Reallocated, "d {d} {at:?}");
            assert_eq!(chain.allocations(), before, "d {d} {at:?}");
            assert_eq!(chain.output(), &texture, "d {d} {at:?}: same texture");
            let reference = fresh(&gpu, &shared, &backdrop, at, sigma, d);
            near(
                &blurred(&gpu, &chain, d),
                &blurred(&gpu, &reference, d),
                chain.region.w / d,
            )
            .unwrap_or_else(|e| panic!("d {d} {at:?}: resized vs fresh: {e}"));
            assert_eq!(
                chain.output_region(),
                region(at.x, at.y, 240, 160),
                "d {d} {at:?}"
            );
        }
    }
    finish(&gpu);
}

/// The texel past the blurred region (the glass shader's bilinear fetch reads it near the
/// edge) repeats the last row and column, as the clamp sampler did for a chain with no
/// reserve; everything further out stays transparent.
#[test]
fn the_border_texel_repeats_the_edge() {
    let gpu = Gpu::new(wgpu::Backends::PRIMARY).expect("these tests need a GPU adapter");
    let shared = BlurPipeline::new(&gpu.device);
    let backdrop = backdrop(&gpu);
    for (sigma, d) in CASES {
        let mut chain = BlurChain::with_reserve(
            &gpu,
            &shared,
            &backdrop,
            region(60, 70, 144, 80),
            [240, 160],
            sigma,
            d,
        );
        let at = region(90, 100, 144, 80);
        chain.set_region(&gpu, at);
        let (out, [tw, th]) = render(&gpu, &chain);
        let (w, h) = (at.w / d, at.h / d);
        let px = |x: u32, y: u32| {
            let i = ((y * tw + x) * 4) as usize;
            out[i..i + 4].to_vec()
        };
        for y in 0..=h {
            assert_eq!(
                px(w, y),
                px(w - 1, y.min(h - 1)),
                "d {d}: column past the edge, row {y}"
            );
        }
        for x in 0..=w {
            assert_eq!(
                px(x, h),
                px(x.min(w - 1), h - 1),
                "d {d}: row past the edge, column {x}"
            );
        }
        for y in 0..th {
            for x in 0..tw {
                if x > w || y > h {
                    assert_eq!(
                        px(x, y),
                        vec![0; 4],
                        "d {d}: texel {x},{y} beyond the border"
                    );
                }
            }
        }
    }
    finish(&gpu);
}

#[test]
fn a_region_beyond_the_reserve_reallocates_once() {
    let gpu = Gpu::new(wgpu::Backends::PRIMARY).expect("these tests need a GPU adapter");
    let shared = BlurPipeline::new(&gpu.device);
    let backdrop = backdrop(&gpu);
    for (sigma, d) in CASES {
        let mut chain = fresh(
            &gpu,
            &shared,
            &backdrop,
            region(100, 100, 128, 64),
            sigma,
            d,
        );
        let built = chain.allocations();
        assert_eq!(chain.reserve(), [128, 64]);

        // Wider than the reserve: one rebuild, which grows the reserve.
        let big = region(80, 120, 200, 64);
        assert!(!chain.fits(big, [0, 0]));
        assert_eq!(chain.set_region(&gpu, big), RegionUpdate::Reallocated);
        let after = chain.allocations();
        assert_eq!(after, built + built, "d {d}: exactly one chain's worth");
        assert_eq!(chain.reserve(), [200, 64]);
        let reference = fresh(&gpu, &shared, &backdrop, big, sigma, d);
        let (a, b) = (render(&gpu, &chain), render(&gpu, &reference));
        assert_eq!(a.1, b.1);
        same(&a.0, &b.0, a.1[0]).unwrap_or_else(|e| panic!("d {d}: grown vs fresh: {e}"));

        // Back inside the grown reserve (also taller than the old one in neither axis, and
        // smaller than both): reused, and the reserve does not shrink.
        for at in [region(10, 10, 128, 64), region(200, 200, 200, 64), big] {
            assert_ne!(
                chain.set_region(&gpu, at),
                RegionUpdate::Reallocated,
                "d {d}"
            );
            assert_eq!(chain.allocations(), after, "d {d} {at:?}");
            assert_eq!(chain.reserve(), [200, 64]);
            let reference = fresh(&gpu, &shared, &backdrop, at, sigma, d);
            near(
                &blurred(&gpu, &chain, d),
                &blurred(&gpu, &reference, d),
                chain.region.w / d,
            )
            .unwrap_or_else(|e| panic!("d {d} {at:?}: {e}"));
        }

        // Asking for a larger reserve ahead reallocates once, then nothing more.
        assert_eq!(
            chain.set_region_reserving(&gpu, big, [320, 200]),
            RegionUpdate::Reallocated
        );
        assert_eq!(chain.reserve(), [320, 200]);
        let grown = chain.allocations();
        assert_eq!(grown, after + built);
        chain.set_region(&gpu, region(0, 0, 320, 200));
        chain.set_region(&gpu, region(5, 5, 100, 100));
        assert_eq!(chain.allocations(), grown, "d {d}");
    }
    finish(&gpu);
}
