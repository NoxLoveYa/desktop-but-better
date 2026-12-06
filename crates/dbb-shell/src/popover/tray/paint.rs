//! Drawing the tray popover: the icons' pictures, the plate under one, the separator and the header tip.

use dbb_glass::{Alpha, Fill, RectF};

use super::super::{pin_room, put_text, IRect, Z_ICON, Z_MARK, Z_PLATE};
use super::{
    px, style, tip_line, GlassWindow, QuadSpec, Tray, HEADER_HINT, ICON_PX, IMAGE_ICON, MAX_SHOWN,
    QUAD_ICON, QUAD_PLATE, QUAD_SEP, TEXT_TIP,
};

impl Tray {
    /// The header's text: the tip of the icon under the pointer (or focused), else a resting line.
    pub(super) fn header_text(&self) -> String {
        match self.hover.or(self.focus).and_then(|i| self.icons.get(i)) {
            Some(v) => tip_line(&v.tip),
            None => HEADER_HINT.to_owned(),
        }
    }

    /// Puts each icon's picture in its image slot, again only when it changed.
    pub(super) fn upload(&mut self, win: &mut GlassWindow) {
        if self.uploaded.len() != self.icons.len() {
            // Slots past the new count are emptied.
            for slot in self.icons.len()..self.uploaded.len() {
                win.clear_image(IMAGE_ICON + slot);
            }
            self.uploaded.resize(self.icons.len(), 0);
        }
        for (i, v) in self.icons.iter().enumerate() {
            let Some(img) = &v.image else {
                if self.uploaded[i] != 0 {
                    win.clear_image(IMAGE_ICON + i);
                    self.uploaded[i] = 0;
                }
                continue;
            };
            if self.uploaded[i] == img.hash {
                continue;
            }
            match win.set_image(IMAGE_ICON + i, &img.rgba, img.w, img.h, Alpha::Straight) {
                Ok(()) => self.uploaded[i] = img.hash,
                Err(e) => log::warn!("tray popover: picture of {:?}: {e}", v.tip),
            }
        }
    }

    /// The plate under the icon the pointer is on (or the focused one). Returns that icon.
    pub(super) fn paint_plate(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) -> Option<usize> {
        let dpi = self.dpi;
        // The plate under the icon the pointer is on (or, without a pointer, the focused one), stronger while pressed.
        let lit = self
            .hover
            .or(self.focus)
            .filter(|i| *i < self.layout.cells.len());
        match lit {
            Some(i) => {
                let pressed = self.pressed.is_some_and(|(p, primary)| p == i && primary);
                win.set_quad(
                    QUAD_PLATE,
                    solid(
                        Z_PLATE,
                        self.layout.cells[i].shifted(origin),
                        px(style::ROW_RADIUS, dpi) as f32,
                        pal.plate_of(pressed),
                        None,
                    ),
                );
            }
            None => win.clear_quad(QUAD_PLATE),
        }
        lit
    }

    /// The pictures of the icons.
    pub(super) fn paint_icons(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let dpi = self.dpi;
        // The pictures. An icon without one (the app gave none, or it could not be read) is a dim disc.
        let side = px(ICON_PX, dpi);
        for (i, v) in self.icons.iter().enumerate() {
            let rect = self.layout.picture(i, side).shifted(origin);
            if v.image.is_some() {
                // White fill: the picture's own colours (the quad's fill tints the texel).
                win.set_quad(
                    QUAD_ICON + i,
                    solid(
                        Z_ICON,
                        rect,
                        0.0,
                        [1.0, 1.0, 1.0, 1.0],
                        Some(IMAGE_ICON + i),
                    ),
                );
            } else {
                win.set_quad(
                    QUAD_ICON + i,
                    solid(Z_ICON, rect, side as f32 / 2.0, pal.dim, None),
                );
            }
        }
        for i in self.icons.len()..MAX_SHOWN {
            win.clear_quad(QUAD_ICON + i);
        }
    }

    /// The separator under the header.
    pub(super) fn paint_separator(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
    ) {
        let dpi = self.dpi;
        // The separator under the header.
        let inset = px(style::ROW_PAD_X, dpi);
        let s = self.layout.separator;
        let line = IRect {
            x: s.x + inset,
            y: s.y + s.h / 2,
            w: s.w - 2 * inset,
            h: px(1, dpi).max(1),
        };
        win.set_quad(
            QUAD_SEP,
            solid(Z_MARK, line.shifted(origin), 0.0, pal.separator, None),
        );
    }

    /// The header: the tip of the icon under the pointer, cut before the pin button.
    pub(super) fn paint_header(
        &self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        lit: Option<usize>,
    ) {
        let dpi = self.dpi;
        let measure = self.measure;
        let label = style::styles(dpi).label;
        let inset = px(style::ROW_PAD_X, dpi);
        // The header: the tip of the icon under the pointer, cut before the pin button.
        let h = self.layout.header;
        let room = (h.w - 2 * inset - pin_room(dpi)).max(1) as u32;
        let text_h = measure("0", &label).1;
        let ink = if lit.is_some() { pal.text } else { pal.dim };
        put_text(
            win,
            TEXT_TIP,
            &self.header_text(),
            label.with_max_width(room),
            [
                origin[0] + (h.x + inset) as f32,
                origin[1] + h.y as f32 + (h.h - text_h) as f32 / 2.0,
            ],
            ink,
        );
    }
}

/// A solid-filled quad.
fn solid(z: i32, rect: RectF, radius: f32, fill: [f32; 4], image: Option<usize>) -> QuadSpec {
    QuadSpec {
        z,
        rect,
        radius,
        fill: Fill::Solid(fill),
        image,
        opacity: 1.0,
    }
}
