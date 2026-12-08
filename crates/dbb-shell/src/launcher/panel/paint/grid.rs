//! The pinned grid of the empty state (§8.1, §8.5): an icon and a name per tile, the dragged tile lifted.

use dbb_glass::{Alpha, RectF};
use dbb_win::glyph::Glyph;
use dbb_win::text::TextStyle;

use super::metrics::{TILE_ICON, TILE_NAME_PX};
use super::{
    white_quad, Cx, IconSource, Painter, Spot, Surface, I_TILE_ICON, MAX_TILES, Q_TILE_ICON,
    T_TILE, Z_ICON, Z_LIFTED,
};
use crate::launcher::panel::drag::TilePlace;

/// Space between a tile's top edge and its icon, design px.
const ICON_TOP: i32 = 10;
/// Space between the icon and the name, design px.
const NAME_GAP: i32 = 6;
/// The room the name leaves at the tile's sides, design px.
const NAME_SIDE: i32 = 4;

impl Painter {
    /// The tiles; how many were drawn.
    pub(super) fn grid(
        &mut self,
        s: &mut dyn Surface,
        icons: &mut dyn IconSource,
        cx: &Cx,
    ) -> usize {
        let mut n = 0;
        for (i, tile) in cx.view.tiles.iter().enumerate().take(MAX_TILES) {
            let Some(rect) = cx.geo.tile_rect(i) else {
                break;
            };
            let place = cx.tiles.get(i).copied().unwrap_or(TilePlace::REST);
            let r = cx.rect(rect);
            let side = cx.px(TILE_ICON) as f32 * place.scale;
            let x = r.x + place.dx + (r.w - side) / 2.0;
            let y =
                r.y + place.dy + cx.px(ICON_TOP) as f32 - (side - cx.px(TILE_ICON) as f32) / 2.0;
            let at = RectF {
                x,
                y,
                w: side,
                h: side,
            };
            let z = if place.lifted { Z_LIFTED } else { Z_ICON };
            match icons.app(&tile.launch, at.w.round().max(1.0) as u32) {
                Some(img) => {
                    s.image(
                        I_TILE_ICON + i,
                        &img.rgba,
                        [img.w, img.h],
                        Alpha::Premultiplied,
                    );
                    s.quad(Q_TILE_ICON + i, white_quad(at, I_TILE_ICON + i, z, cx.fade));
                }
                None => {
                    s.clear_image(I_TILE_ICON + i);
                    self.glyph(s, (Q_TILE_ICON + i, Glyph::Window), at, cx.pal.text, cx);
                }
            }
            let lit = cx.view.focus == Some(dbb_launcher::view::Focus::Tile(i));
            let ink = if lit { cx.pal.plate_text } else { cx.pal.text };
            let avail = (r.w - 2.0 * cx.px(NAME_SIDE) as f32).max(1.0) as u32;
            let style =
                TextStyle::regular(cx.px(TILE_NAME_PX as i32).max(1) as u32).with_max_width(avail);
            let cy = y + side + cx.px(NAME_GAP) as f32 + style.px as f32 * 0.65;
            let spot = Spot::centre(r.x + place.dx + r.w / 2.0, cy);
            self.text(s, T_TILE + i, &tile.name, style, spot, ink, cx);
            n += 1;
        }
        n
    }
}
