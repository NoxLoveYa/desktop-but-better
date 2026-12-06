//! The glass layer: one `dbb_glass::Scene` in `Layer` mode that draws the pieces of [`super::pieces`] into a texture of the
//! window's size, and shows that texture to egui as its bottom shape (`docs/settings-glass.md` 4.1 and 6).
//!
//! The layer is cached. [`GlassLayer::sync`] compares what is wanted with what the scene holds and touches the scene only
//! when the pieces, the look or the size changed; [`GlassLayer::draw`] records passes only when the scene says something
//! changed. A frame in which only text moved costs no glass work, and the texture stays as it was.
//!
//! The scene's canvas (its backdrop texture) is never written in option B: the overlay glass reads nothing, the canvas
//! only gives the scene its size, the window grown by [`pieces::grow`] on every side.

use dbb_glass::{wgpu, GlassItem, Gpu, ItemId, ItemKind, LayerPipelines, Scene, SceneOutput};

use super::look::Look;
use super::pieces::{self, Piece};

/// What the scene was last synced to.
struct Synced {
    pieces: Vec<Piece>,
    look: Look,
    ppp: f32,
}

pub struct GlassLayer {
    scene: Scene,
    /// What the scene draws into and egui shows.
    texture: wgpu::Texture,
    id: egui::TextureId,
    /// The window's size in px, and the canvas margin.
    size: [u32; 2],
    grow: u32,
    /// The scene's glass items, one per piece, in the order of the pieces.
    slots: Vec<ItemId>,
    synced: Option<Synced>,
}

fn output(size: [u32; 2], grow: u32) -> SceneOutput {
    SceneOutput::Layer {
        origin: [grow as i32; 2],
        size,
        clear: wgpu::Color::TRANSPARENT,
    }
}

fn textures(gpu: &Gpu, size: [u32; 2], grow: u32) -> (wgpu::Texture, wgpu::Texture) {
    (
        gpu.target(
            "dbb-settings glass canvas",
            size[0] + 2 * grow,
            size[1] + 2 * grow,
        ),
        gpu.target("dbb-settings glass layer", size[0], size[1]),
    )
}

impl GlassLayer {
    /// An empty layer for a window of `size` px at `ppp` pixels per point; its texture is registered with `renderer`.
    pub fn new(gpu: &Gpu, renderer: &mut egui_wgpu::Renderer, size: [u32; 2], ppp: f32) -> Self {
        let size = size.map(|v| v.max(1));
        let grow = pieces::grow(ppp);
        let (canvas, texture) = textures(gpu, size, grow);
        let pipelines = LayerPipelines::new(&gpu.device, &gpu.queue);
        let scene = Scene::new(gpu, &pipelines, &canvas, output(size, grow));
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let id = renderer.register_native_texture(&gpu.device, &view, wgpu::FilterMode::Nearest);
        Self {
            scene,
            texture,
            id,
            size,
            grow,
            slots: Vec::new(),
            synced: None,
        }
    }

    /// The egui texture the layer is shown through.
    pub fn texture_id(&self) -> egui::TextureId {
        self.id
    }

    /// New textures for a new window size or scale: the egui texture keeps its id.
    fn rebuild(
        &mut self,
        gpu: &Gpu,
        renderer: &mut egui_wgpu::Renderer,
        size: [u32; 2],
        grow: u32,
    ) {
        let (canvas, texture) = textures(gpu, size, grow);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        renderer.update_egui_texture_from_wgpu_texture(
            &gpu.device,
            &view,
            wgpu::FilterMode::Nearest,
            self.id,
        );
        self.scene.set_backdrop(&canvas);
        self.scene.set_output(output(size, grow));
        self.texture = texture;
        self.size = size;
        self.grow = grow;
        self.synced = None;
    }

    /// Brings the scene to `pieces`; equal pieces, look and size leave it untouched. `true` when it was changed.
    pub fn sync(
        &mut self,
        gpu: &Gpu,
        renderer: &mut egui_wgpu::Renderer,
        pieces: &[Piece],
        look: &Look,
        size: [u32; 2],
        ppp: f32,
    ) -> bool {
        let size = size.map(|v| v.max(1));
        let grow = pieces::grow(ppp);
        if size != self.size || grow != self.grow {
            self.rebuild(gpu, renderer, size, grow);
        }
        if self
            .synced
            .as_ref()
            .is_some_and(|s| s.pieces == pieces && s.look == *look && s.ppp == ppp)
        {
            return false;
        }
        self.set_items(&pieces::items(pieces, look, ppp));
        self.synced = Some(Synced {
            pieces: pieces.to_vec(),
            look: *look,
            ppp,
        });
        true
    }

    fn set_items(&mut self, items: &[(i32, GlassItem)]) {
        for (i, (z, item)) in items.iter().enumerate() {
            match self.slots.get(i) {
                Some(&id) => {
                    self.scene.set_z(id, *z);
                    self.scene.set_glass(id, item);
                }
                None => {
                    let id = self.scene.insert(*z, ItemKind::Glass(item.clone()));
                    // The overlay reads nothing: no piece depends on the ones below it.
                    self.scene.set_reads_backdrop(id, true);
                    self.slots.push(id);
                }
            }
        }
        for id in self.slots.drain(items.len().min(self.slots.len())..) {
            self.scene.remove(id);
        }
    }

    /// Draws the layer when the scene changed since the last call. `Ok(true)` when passes were recorded.
    pub fn draw(&mut self, gpu: &Gpu) -> Result<bool, String> {
        if !self.scene.prepare(gpu).map_err(|e| e.to_string())? {
            return Ok(false);
        }
        let view = self
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.scene.encode_layer(&mut encoder, &view, None);
        gpu.queue.submit([encoder.finish()]);
        Ok(true)
    }

    /// The layer's pixels (tests).
    #[cfg(test)]
    pub fn read(&self, gpu: &Gpu) -> Vec<u8> {
        gpu.read_rgba8(&self.texture)
    }
}

#[cfg(test)]
mod tests;
