//! The model-to-scene contract on a headless device (no window, no desktop): what `Items::sync` puts into a real
//! `Scene`, that it draws once and then nothing, and what the overlay layer holds. Skipped when there is no DX12
//! adapter.

use super::*;
use crate::glass_window::content::QuadSpec;
use dbb_glass::{Alpha, Fill, Gpu, LayerPipelines, RectF};

mod bench;
mod dock;
mod frame_cost;
mod removal;
mod replace;
mod scene;
mod timing;
mod warm;

/// A top bar window at 100 %: the 37 px strip plus the 4 px film.
const WINDOW: [u32; 2] = [1920, 41];

struct Rig {
    gpu: Gpu,
    scene: Scene,
    items: Items,
    content: Content,
    look: Look,
    window: [u32; 2],
    grow: Option<u32>,
}

fn rig() -> Option<Rig> {
    rig_sized(WINDOW, None)
}

/// A rig for a window of `window` px; with `grow` the canvas is the window grown by it on every side (refraction).
fn rig_sized(window: [u32; 2], grow: Option<u32>) -> Option<Rig> {
    let gpu = Gpu::new(wgpu::Backends::DX12).ok()?;
    let pipelines = LayerPipelines::new(&gpu.device, &gpu.queue);
    let g = grow.unwrap_or(0);
    let backdrop = gpu.target("test canvas", window[0] + 2 * g, window[1] + 2 * g);
    if grow.is_some() {
        // A refraction canvas holds the backdrop: mid grey, opaque.
        let grey = vec![128u8; ((window[0] + 2 * g) * (window[1] + 2 * g) * 4) as usize];
        gpu.queue.write_texture(
            backdrop.as_image_copy(),
            &grey,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some((window[0] + 2 * g) * 4),
                rows_per_image: Some(window[1] + 2 * g),
            },
            wgpu::Extent3d {
                width: window[0] + 2 * g,
                height: window[1] + 2 * g,
                depth_or_array_layers: 1,
            },
        );
    }
    let output = SceneOutput::Layer {
        origin: [g as i32; 2],
        size: window,
        clear: clear(),
    };
    let scene = Scene::new(&gpu, &pipelines, &backdrop, output);
    Some(Rig {
        gpu,
        scene,
        items: Items::default(),
        content: Content::default(),
        look: Look::default(),
        window,
        grow,
    })
}

fn rect(x: f32, w: f32) -> RectF {
    RectF {
        x,
        y: 5.0,
        w,
        h: 32.0,
    }
}

impl Rig {
    fn sync(&mut self) {
        let canvas = Canvas {
            window: self.window,
            grow: self.grow,
        };
        self.items.sync(
            &mut self.scene,
            &self.gpu,
            &self.content,
            &self.look,
            96,
            canvas,
        );
    }

    /// Syncs, prepares, and says whether a frame is owed.
    fn owed(&mut self) -> bool {
        self.sync();
        self.scene.prepare(&self.gpu).expect("prepare")
    }

    fn draw(&mut self) -> Vec<u8> {
        let target = self
            .gpu
            .target("test layer", self.window[0], self.window[1]);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.scene.encode_layer(&mut enc, &view, None);
        self.gpu.queue.submit([enc.finish()]);
        self.gpu.read_rgba8(&target)
    }

    fn alpha(px: &[u8], x: u32, y: u32) -> u8 {
        px[((y * WINDOW[0] + x) * 4 + 3) as usize]
    }
}

// The luma read: no waiting, every rectangle in one buffer.

/// A texture whose texel `(x, y)` is `[x, y, 7, 255]`.
fn gradient(gpu: &Gpu, w: u32, h: u32) -> wgpu::Texture {
    let texture = gpu.backdrop_texture("test backdrop", w, h, BACKDROP_FORMAT);
    let mut data = Vec::new();
    for y in 0..h {
        for x in 0..w {
            data.extend_from_slice(&[x as u8, y as u8, 7, 255]);
        }
    }
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &data,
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
    texture
}

/// Looks (never waits) until the read is ready; the bound only keeps a broken driver from hanging the test.
fn collect(gpu: &Gpu, rb: Readback) -> Option<(Vec<Vec<u8>>, wgpu::Buffer)> {
    for _ in 0..200_000 {
        match look_at_read(gpu, &rb) {
            ReadLook::Waiting => std::thread::yield_now(),
            ReadLook::Ready => return finish_read(rb),
            ReadLook::Failed => return None,
        }
    }
    panic!("the read never finished");
}

#[test]
fn one_read_copies_every_rectangle_and_is_collected_without_waiting() {
    let Ok(gpu) = Gpu::new(wgpu::Backends::DX12) else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    let texture = gradient(&gpu, 80, 60);
    let mut spare = None;
    // Two rectangles of different widths (different padded rows) in one buffer.
    let rb = begin_read(
        &gpu,
        &texture,
        &[[2, 3, 5, 4], [10, 20, 40, 2]],
        &mut spare,
        7,
        None,
    )
    .expect("inside the texture");
    assert_eq!(rb.epoch, 7);
    let (pixels, buffer) = collect(&gpu, rb).expect("mapped");
    assert_eq!(pixels.len(), 2);
    assert_eq!(pixels[0].len(), 5 * 4 * 4);
    assert_eq!(
        &pixels[0][..4],
        &[2, 3, 7, 255],
        "the first texel of the first rectangle"
    );
    assert_eq!(
        &pixels[0][(5 + 4) * 4..][..4],
        &[6, 4, 7, 255],
        "row 1, column 4"
    );
    assert_eq!(pixels[1].len(), 40 * 2 * 4);
    assert_eq!(
        &pixels[1][..4],
        &[10, 20, 7, 255],
        "the second rectangle starts where its own rows do"
    );
    assert_eq!(
        &pixels[1][(40 + 39) * 4..][..4],
        &[49, 21, 7, 255],
        "its last texel"
    );

    // The buffer is used again by the next read of the same size or smaller, and not by a bigger one.
    let size = buffer.size();
    spare = Some(buffer);
    let again = begin_read(&gpu, &texture, &[[0, 0, 3, 3]], &mut spare, 8, None).expect("inside");
    assert!(
        spare.is_none() && again.buffer.size() == size,
        "the spare buffer was reused"
    );
    let (_, buffer) = collect(&gpu, again).expect("mapped");
    spare = Some(buffer);
    let bigger =
        begin_read(&gpu, &texture, &[[0, 0, 80, 60]], &mut spare, 9, None).expect("inside");
    assert!(
        bigger.buffer.size() > size,
        "a bigger read makes a bigger buffer"
    );
}

#[test]
fn a_read_outside_the_texture_or_without_rectangles_starts_nothing() {
    let Ok(gpu) = Gpu::new(wgpu::Backends::DX12) else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    let texture = gradient(&gpu, 80, 60);
    let mut spare = None;
    assert!(begin_read(&gpu, &texture, &[], &mut spare, 0, None).is_none());
    for bad in [[-1, 0, 5, 5], [0, 0, 0, 5], [76, 0, 5, 5], [0, 58, 5, 5]] {
        assert!(
            begin_read(&gpu, &texture, &[[0, 0, 5, 5], bad], &mut spare, 0, None).is_none(),
            "{bad:?}"
        );
    }
}

#[test]
fn a_read_sees_the_copy_that_rides_in_its_submit() {
    let Ok(gpu) = Gpu::new(wgpu::Backends::DX12) else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    let (w, h) = (16u32, 8u32);
    let texture = gradient(&gpu, w, h);
    // What the pending ring frame would hold: a flat colour the gradient does not have at (0, 0).
    let frame = gpu.backdrop_texture("test frame", w, h, BACKDROP_FORMAT);
    gpu.queue.write_texture(
        frame.as_image_copy(),
        &[200u8, 100, 50, 255].repeat((w * h) as usize),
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
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_texture(
        frame.as_image_copy(),
        texture.as_image_copy(),
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    let mut spare = None;
    let rb = begin_read(
        &gpu,
        &texture,
        &[[0, 0, 2, 2]],
        &mut spare,
        1,
        Some(encoder.finish()),
    )
    .expect("inside the texture");
    let (pixels, _) = collect(&gpu, rb).expect("mapped");
    assert_eq!(&pixels[0][..4], &[200, 100, 50, 255], "the copy ran first");

    // A read that cannot start still submits the copy it was given: the frame is not lost.
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_texture(
        frame.as_image_copy(),
        texture.as_image_copy(),
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    assert!(begin_read(&gpu, &texture, &[], &mut spare, 2, Some(encoder.finish())).is_none());
}
