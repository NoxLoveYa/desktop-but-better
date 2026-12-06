//! Our own glyphs (`dbb_win::glyph`) as egui textures: rasterised once per glyph and pixel size, kept in the context's
//! temporary data, painted tinted.

use std::collections::HashMap;

use dbb_win::glyph::{self, Glyph};
use egui::{Color32, Rect, TextureHandle, TextureOptions, Ui};

type Cache = HashMap<(Glyph, u32), TextureHandle>;

fn texture(ctx: &egui::Context, g: Glyph, px: u32) -> Option<TextureHandle> {
    let id = egui::Id::NULL.with("dbb-glyph-cache");
    let cached = ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with::<Cache>(id, HashMap::new)
            .get(&(g, px))
            .cloned()
    });
    if cached.is_some() {
        return cached;
    }
    // Outside `data_mut`: loading a texture takes the context lock that `data_mut` holds.
    let img = glyph::rasterize(g, px)?;
    let size = [img.size[0] as usize, img.size[1] as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, &img.rgba);
    let handle = ctx.load_texture(format!("glyph-{g:?}-{px}"), color, TextureOptions::LINEAR);
    ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with::<Cache>(id, HashMap::new)
            .insert((g, px), handle.clone())
    });
    Some(handle)
}

/// Paints `g` in a square `size` points wide, centred on `centre`, in `tint`. The square is put on the pixel grid so a
/// 1:1 glyph stays sharp.
pub fn paint(ui: &Ui, g: Glyph, centre: egui::Pos2, size: f32, tint: Color32) {
    let ppp = ui.ctx().pixels_per_point();
    let px = (size * ppp).round().max(1.0) as u32;
    let Some(tex) = texture(ui.ctx(), g, px) else {
        return;
    };
    let side = px as f32 / ppp;
    let snap = |v: f32| (v * ppp).round() / ppp;
    let min = egui::pos2(snap(centre.x - side / 2.0), snap(centre.y - side / 2.0));
    let rect = Rect::from_min_size(min, egui::vec2(side, side));
    ui.painter().image(
        tex.id(),
        rect,
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        tint,
    );
}
