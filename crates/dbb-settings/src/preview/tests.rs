use super::*;
use crate::model::{is_dark, Model};
use crate::rows::Value;
use dbb_config::Settings;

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

/// The edits the Appearance page makes, one per `glass.*` key, as `(key, new value)`. Each differs from the start below.
fn edits() -> Vec<(&'static str, Value)> {
    let n = |v: f64| Value::Num(v);
    let name = |s: &str| Value::Name(s.into());
    vec![
        ("glass.appearance", n(0.9)),
        ("glass.opacity", n(0.5)),
        ("glass.edge_dark", n(0.9)),
        ("glass.blur", n(2.0)),
        ("glass.refraction", n(2.0)),
        ("glass.scheme", name("light")),
        ("glass.mode", name("dwm")),
    ]
}

/// A working copy in the refraction mode on a dark window: every `glass.*` key shows in the pill from here.
fn model() -> Model {
    let mut m = Model::new(Settings::default());
    assert!(m.change("glass.mode", Value::Name("refraction".into())));
    assert!(m.change("glass.scheme", Value::Name("dark".into())));
    m
}

/// The look the window builds for `m` (`app::running` `update_preview`: `applied.0` is the resolved scheme).
fn look_of(m: &Model) -> Look {
    Look::of(&m.settings.glass, is_dark(m.settings.glass.scheme, true))
}

/// The path of a click on a control: `Model::change` (what `Action::Change` ends in) queues the key for the write and
/// the next frame builds the look from the working copy. Each `glass.*` edit changes the look and the pill's parameters.
#[test]
fn every_glass_edit_changes_the_look_and_the_pill_of_the_next_frame() {
    for (key, value) in edits() {
        let mut m = model();
        m.queue.take();
        let (look_before, pill_before) = (look_of(&m), format!("{:?}", pill(&look_of(&m))));
        assert!(m.change(key, value), "{key}");
        assert_eq!(m.queue.take().len(), 1, "{key} is queued for the file");
        assert_ne!(look_of(&m), look_before, "{key}: the look");
        assert_ne!(
            format!("{:?}", pill(&look_of(&m))),
            pill_before,
            "{key}: the pill"
        );
    }
}

/// The settings the window opens with (the file read at start) are the ones the first strip is built from.
#[test]
fn the_first_look_is_built_from_the_loaded_settings() {
    let mut s = Settings::default();
    s.glass.appearance = 0.8;
    s.glass.blur = 1.5;
    s.glass.mode = dbb_config::GlassMode::Refraction;
    let m = Model::with_warnings(s, &[]);
    let look = look_of(&m);
    assert_eq!(
        (look.appearance, look.blur, look.refracting),
        (0.8, 1.5, true)
    );
    assert_ne!(
        format!("{:?}", pill(&look)),
        format!("{:?}", pill(&Look::of(&Settings::default().glass, true)))
    );
}

/// The real thing on the GPU (skipped without one): after each `glass.*` edit the strip is drawn again and its pixels
/// differ from the strip before it; the first draw already shows the loaded settings.
#[test]
fn every_glass_edit_redraws_the_strip_with_other_pixels() {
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
    let mut m = model();
    let mut shown = |preview: &mut Preview, m: &Model| {
        preview
            .update(&gpu, &mut renderer, size, 1.0, look_of(m))
            .expect("drawn");
        let b = preview.built.as_ref().unwrap();
        assert_eq!(b.drawn, Some(look_of(m)));
        gpu.read_rgba8(&b.target)
    };
    for (key, value) in edits() {
        let before = shown(&mut preview, &m);
        assert!(m.change(key, value), "{key}");
        let after = shown(&mut preview, &m);
        assert_ne!(before, after, "{key}: the strip's pixels");
    }
    assert_eq!(gpu.error_count(), 0);
}

fn gpu_and_renderer() -> Option<(Gpu, egui_wgpu::Renderer)> {
    let gpu = Gpu::new(wgpu::Backends::DX12).ok()?;
    let renderer = egui_wgpu::Renderer::new(
        &gpu.device,
        dbb_glass::FORMAT,
        egui_wgpu::RendererOptions::default(),
    );
    Some((gpu, renderer))
}

/// The largest change of any colour channel between two strips.
fn max_change(a: &[u8], b: &[u8]) -> u32 {
    a.chunks(4)
        .zip(b.chunks(4))
        .flat_map(|(p, q)| (0..3).map(|c| u32::from(p[c].abs_diff(q[c]))))
        .max()
        .unwrap()
}

/// The real thing on the GPU (skipped without one): the backdrop is the picture with the pattern inside the pill's
/// rectangle only, and a scheme change rewrites the ink without building the strip again.
#[test]
fn the_backdrop_has_the_pattern_under_the_pill_only() {
    let Some((gpu, mut renderer)) = gpu_and_renderer() else {
        return;
    };
    let mut preview = Preview::new(&gpu);
    let size = [606.0, 70.0];
    preview
        .update(&gpu, &mut renderer, size, 1.0, look())
        .unwrap();
    let b = preview.built.as_ref().unwrap();
    let (base, backdrop) = (b.base.clone(), gpu.read_rgba8(&b.backdrop));
    assert_eq!(base, sample_backdrop(606, 70));
    // The pill is 180 by 30 px at the centre: x 213..393, y 20..50.
    let mut inside = 0;
    for y in 0..70 {
        for x in 0..606 {
            let i = (y * 606 + x) * 4;
            if (213..393).contains(&x) && (20..50).contains(&y) {
                inside += usize::from(backdrop[i..i + 4] != base[i..i + 4]);
            } else {
                assert_eq!(
                    backdrop[i..i + 4],
                    base[i..i + 4],
                    "({x}, {y}) is outside the pill"
                );
            }
        }
    }
    assert!(inside > 1000, "{inside} pixels carry the pattern");
    // Light scheme: the ink turns dark on the same buffers (the strip is not rebuilt: same texture id).
    let id = b.id;
    let light = Look {
        light: true,
        ..look()
    };
    assert_eq!(
        preview.update(&gpu, &mut renderer, size, 1.0, light),
        Some(id)
    );
    let b = preview.built.as_ref().unwrap();
    let relit = gpu.read_rgba8(&b.backdrop);
    assert_ne!(relit, backdrop);
    let i = (35 * 606 + 303 + 1) * 4; // one px right of the centre column, the middle row (35 % 3 = 2 from 20: a line row)
    let line = |px: &[u8]| px[i..i + 3].iter().map(|&v| u32::from(v)).sum::<u32>();
    assert!(line(&relit) < line(&base) && line(&base) < line(&backdrop));
    assert!(b.pattern_light);
    assert_eq!(gpu.error_count(), 0);
}

/// The real thing on the GPU (skipped without one): every step of blur and of refraction moves the strip's pixels by 40
/// levels or more, in both schemes (before the pattern the sample backdrop moved by at most 7). Without the lens
/// (option B) the refraction steps change nothing and the blur steps still show.
#[test]
fn each_blur_and_refraction_step_is_clearly_visible() {
    let Some((gpu, mut renderer)) = gpu_and_renderer() else {
        return;
    };
    let size = [606.0, 70.0];
    for light in [false, true] {
        for refracting in [true, false] {
            let mut preview = Preview::new(&gpu);
            let base = Look {
                light,
                refracting,
                ..look()
            };
            let mut shot = |l: Look| {
                preview.update(&gpu, &mut renderer, size, 1.0, l).unwrap();
                gpu.read_rgba8(&preview.built.as_ref().unwrap().target)
            };
            let middle = shot(base);
            for blur in [0.0, 2.0] {
                let n = max_change(&middle, &shot(Look { blur, ..base }));
                assert!(n >= 40, "light {light} lens {refracting}: blur {blur}: {n}");
            }
            for refraction in [0.0, 2.0] {
                let n = max_change(&middle, &shot(Look { refraction, ..base }));
                if refracting {
                    assert!(n >= 40, "light {light}: refraction {refraction}: {n}");
                } else {
                    assert_eq!(n, 0, "option B has no lens: refraction {refraction}");
                }
            }
        }
    }
    assert_eq!(gpu.error_count(), 0);
}
