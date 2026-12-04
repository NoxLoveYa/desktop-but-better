//! Offscreen render of the bubble and the CPU compositing used by the PNG exports.

use super::{Gfx, Scene};
use crate::settings::Settings;

/// Renders the scene into a fresh offscreen texture and reads it back: premultiplied RGBA8,
/// window-sized. The same passes as the screen, so it shows what the screen shows.
pub fn render_offscreen(
    gfx: &Gfx,
    scene: &mut Scene,
    settings: &Settings,
) -> Result<Vec<u8>, String> {
    scene.prepare(gfx, settings)?;
    let target = gfx.gpu.target("offscreen", scene.size[0], scene.size[1]);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = gfx
        .gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    scene.encode(&mut encoder, &view, settings, None);
    gfx.gpu.queue.submit([encoder.finish()]);
    Ok(gfx.gpu.read_rgba8(&target))
}

/// What the screen shows: the premultiplied layer blended over the captured backdrop.
/// Output is opaque RGBA8.
pub fn composite_over(layer: &[u8], backdrop_bgra: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(layer.len());
    for (l, b) in layer
        .as_chunks::<4>()
        .0
        .iter()
        .zip(backdrop_bgra.as_chunks::<4>().0.iter())
    {
        let inv = 255 - u32::from(l[3]);
        // Backdrop is BGRA; the layer is RGBA.
        let back = [b[2], b[1], b[0]];
        for c in 0..3 {
            let v = u32::from(l[c]) * 255 + u32::from(back[c]) * inv;
            out.push(((v + 127) / 255).min(255) as u8);
        }
        out.push(255);
    }
    out
}

/// Swaps BGRA to RGBA and forces alpha to 255 (captures may carry alpha 0).
pub fn bgra_to_rgba_opaque(bgra: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bgra.len());
    for p in bgra.as_chunks::<4>().0 {
        out.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    out
}
