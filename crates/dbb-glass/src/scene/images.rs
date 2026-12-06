//! The images of a scene: upload, replace and free, and the lookup that quads use.

use super::{
    item::{in_order, ImageEntry},
    ImageId, ItemKind, Scene, SceneError,
};
use crate::{
    content::{Alpha, ContentImage},
    gpu::Gpu,
};

impl Scene {
    /// Uploads an RGBA8 image (`w * h * 4` bytes), premultiplying it on the CPU when `alpha`
    /// is `Straight`, and returns its id. Quads reference it by id, so many quads share one
    /// texture. There are no mipmaps: supply icons at about the drawn size.
    pub fn add_image(
        &mut self,
        gpu: &Gpu,
        rgba: &[u8],
        w: u32,
        h: u32,
        alpha: Alpha,
    ) -> Result<ImageId, SceneError> {
        let image = ContentImage::new(&gpu.device, &gpu.queue, "scene image", rgba, w, h, alpha)
            .map_err(SceneError::BadImage)?;
        let id = ImageId {
            scene: self.scene_tag,
            index: self.next_image,
        };
        self.next_image += 1;
        self.image_stamp += 1;
        self.images.push(ImageEntry {
            id,
            version: self.image_stamp,
            image,
        });
        Ok(id)
    }

    /// Replaces the pixels (and the size) of an image: the way to re-rasterise a label, an
    /// icon or an SVG after a size or DPI change. Every quad that uses it gets a new bind
    /// group and one uniform write at the next `prepare`; nothing is re-planned. On an error
    /// the old image stays.
    pub fn replace_image(
        &mut self,
        gpu: &Gpu,
        id: ImageId,
        rgba: &[u8],
        w: u32,
        h: u32,
        alpha: Alpha,
    ) -> Result<(), SceneError> {
        if self.image(id).is_none() {
            return Err(SceneError::UnknownImage { id });
        }
        let image = ContentImage::new(&gpu.device, &gpu.queue, "scene image", rgba, w, h, alpha)
            .map_err(SceneError::BadImage)?;
        self.image_stamp += 1;
        let stamp = self.image_stamp;
        if let Some(entry) = self.images.iter_mut().find(|entry| entry.id == id) {
            entry.image = image;
            entry.version = stamp;
        }
        let mut visible_use = false;
        for item in &mut self.items {
            if matches!(&item.kind, ItemKind::Quad(quad) if quad.image == Some(id)) {
                item.uniforms_dirty = true;
                visible_use |= in_order(item);
            }
        }
        if visible_use {
            self.dirty.frame = true;
        }
        Ok(())
    }

    /// Frees an image. A quad that still references it (visible or not) is an error.
    pub fn remove_image(&mut self, id: ImageId) -> Result<(), SceneError> {
        let Some(index) = self.images.iter().position(|entry| entry.id == id) else {
            return Err(SceneError::UnknownImage { id });
        };
        let used = self
            .items
            .iter()
            .any(|item| matches!(&item.kind, ItemKind::Quad(quad) if quad.image == Some(id)));
        if used {
            return Err(SceneError::ImageInUse { id });
        }
        self.images.remove(index);
        Ok(())
    }

    pub(super) fn image(&self, id: ImageId) -> Option<&ImageEntry> {
        self.images.iter().find(|entry| entry.id == id)
    }
}
