use super::*;

fn look() -> Look {
    Look {
        appearance: 0.5,
        opacity: 1.0,
        edge_dark: 0.5,
        blur: 1.0,
        refraction: 1.0,
        light: false,
        refracting: true,
    }
}

#[test]
fn the_sample_backdrop_is_opaque_coloured_and_dark_blue_at_the_corner() {
    let (w, h) = (200, 40);
    let px = sample_backdrop(w, h);
    assert_eq!(px.len(), (w * h * 4) as usize);
    assert!(px.chunks(4).all(|p| p[3] == 255));
    let at = |x: u32, y: u32| &px[((y * w + x) * 4) as usize..][..3];
    let corner = at(w - 1, 0);
    assert!(corner[2] > corner[0] && corner[2] > corner[1], "{corner:?}");
    // The orange blob: red clearly above blue.
    let orange = at((0.40 * w as f32) as u32, (0.55 * h as f32) as u32);
    assert!(orange[0] > 150 && orange[0] > orange[2] + 60, "{orange:?}");
}

/// The real thing on the GPU (skipped without one): the target keeps the backdrop round the pill, the pill changes
/// pixels in the middle, and a different look draws again while the same look draws nothing.
#[test]
fn the_strip_is_the_backdrop_with_a_pill_on_it() {
    let Ok(gpu) = Gpu::new(wgpu::Backends::DX12) else {
        return;
    };
    let mut renderer = egui_wgpu::Renderer::new(
        &gpu.device,
        dbb_glass::FORMAT,
        egui_wgpu::RendererOptions::default(),
    );
    let mut preview = Preview::new(&gpu);
    let size = [606.0, 70.0];
    let id = preview
        .update(&gpu, &mut renderer, size, 1.0, look())
        .expect("drawn");
    let b = preview.built.as_ref().unwrap();
    assert_eq!((b.size, b.id), ([606, 70], id));
    let backdrop = gpu.read_rgba8(&b.backdrop);
    let target = gpu.read_rgba8(&b.target);
    let at = |px: &[u8], x: usize, y: usize| px[(y * 606 + x) * 4..][..4].to_vec();
    // Far from the pill: the target is the backdrop, and the backdrop is not black.
    assert_eq!(at(&target, 20, 35), at(&backdrop, 20, 35));
    assert!(
        at(&backdrop, 20, 35)[..3].iter().any(|&v| v > 10),
        "{:?}",
        at(&backdrop, 20, 35)
    );
    // Inside the pill the glass changed something.
    assert!(
        (0..30).any(|i| at(&target, 303 - 60 + i * 4, 35) != at(&backdrop, 303 - 60 + i * 4, 35))
    );
    // The same look draws nothing; another look draws again.
    let drawn = |p: &Preview| p.built.as_ref().unwrap().drawn;
    preview
        .update(&gpu, &mut renderer, size, 1.0, look())
        .unwrap();
    assert_eq!(drawn(&preview), Some(look()));
    let other = Look {
        appearance: 1.0,
        ..look()
    };
    preview
        .update(&gpu, &mut renderer, size, 1.0, other)
        .unwrap();
    assert_eq!(drawn(&preview), Some(other));
    assert_eq!(gpu.error_count(), 0);
}

#[test]
fn resampling_keeps_a_flat_picture_and_the_size() {
    let src: Vec<u8> = (0..4 * 3 * 4)
        .map(|i| if i % 4 == 3 { 255 } else { 100 })
        .collect();
    let out = resample(&src, [4, 3], [10, 7]);
    assert_eq!(out.len(), 10 * 7 * 4);
    assert!(out.chunks(4).all(|p| p == [100, 100, 100, 255]));
}

#[test]
fn the_pill_takes_the_settings_and_its_shadow_fits_the_room() {
    let l = Look {
        appearance: 0.25,
        opacity: 0.8,
        edge_dark: 0.3,
        blur: 1.0,
        refraction: 1.0,
        light: true,
        refracting: true,
    };
    let p = pill_params(&l, [180.0, 30.0], 15.0, 96.0, 20);
    assert_eq!(
        (p.appearance, p.opacity, p.edge_dark, p.scheme),
        (0.25, 0.8, 0.3, 1.0)
    );
    assert_eq!((p.size_px, p.corner_radius_px), ([180.0, 30.0], 15.0));
    assert!(i64::from(p.resolve().margin) <= 20);
    // No room at all: the shadow goes.
    let none = pill_params(&look(), [180.0, 30.0], 15.0, 96.0, 0);
    assert_eq!(none.shadow_opacity, 0.0);
    assert_eq!(
        pill_params(&look(), [180.0, 30.0], 15.0, 96.0, 100).scheme,
        0.0
    );
}

fn pill(l: &Look) -> GlassParams {
    pill_params(l, [180.0, 30.0], 15.0, 96.0, 100)
}

#[test]
fn every_appearance_key_changes_the_pill() {
    let base = look();
    let same = format!("{:?}", pill(&base));
    assert_eq!(same, format!("{:?}", pill(&base)));
    let changed = [
        Look {
            appearance: 0.9,
            ..base
        },
        Look {
            opacity: 0.5,
            ..base
        },
        Look {
            edge_dark: 0.1,
            ..base
        },
        Look { blur: 2.0, ..base },
        Look {
            refraction: 0.5,
            ..base
        },
        Look {
            light: true,
            ..base
        },
        Look {
            refracting: false,
            ..base
        },
    ];
    for l in changed {
        assert_ne!(format!("{:?}", pill(&l)), same, "{l:?}");
    }
}

#[test]
fn blur_and_refraction_reach_the_pill_like_the_bars() {
    let d = GlassParams::default();
    let p = pill(&Look {
        blur: 0.5,
        refraction: 2.0,
        ..look()
    });
    assert_eq!(
        (p.blur_scale, p.lens_disp_rel),
        (0.5 * d.blur_scale, 2.0 * d.lens_disp_rel)
    );
}

#[test]
fn option_b_is_the_frosted_pill_without_the_lens() {
    let lens = pill(&look());
    let b = pill(&Look {
        refracting: false,
        ..look()
    });
    assert!(lens.lens_disp_rel > 0.0);
    assert_eq!((b.lens_disp_rel, b.chroma_max, b.spill), (0.0, 0.0, 0.0));
    // The body and the edge are the same glass.
    assert_eq!(
        (b.blur_scale, b.appearance, b.rim_peak),
        (lens.blur_scale, lens.appearance, lens.rim_peak)
    );
}
