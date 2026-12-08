//! The search field: the magnifier, the query (or the placeholder), the selected part of it and the caret (§8.1).

use dbb_glass::RectF;
use dbb_launcher::layout::CARET_H;
use dbb_win::glyph::Glyph;
use dbb_win::text::TextStyle;

use super::metrics::{MAGNIFIER, QUERY_PX, ROW_PAD};
use super::{
    Cx, Painter, Spot, Surface, Q_CARET, Q_MAGNIFIER, Q_SELECTION, T_PLACEHOLDER, T_QUERY, Z_CARET,
    Z_PLATE,
};

/// The placeholder of the empty field.
pub(super) const PLACEHOLDER: &str = "Search apps, files and settings";
/// How much of the ink the placeholder keeps (§8.1: 50 %).
const PLACEHOLDER_ALPHA: f32 = 0.5;

impl Painter {
    pub(super) fn field(&mut self, s: &mut dyn Surface, cx: &Cx) {
        let field = cx.geo.field();
        let side = cx.px(MAGNIFIER) as f32;
        let cy = (field.top + field.bottom) as f32 / 2.0 + cx.shift[1];
        let at = RectF {
            x: (field.left + cx.px(ROW_PAD)) as f32 + cx.shift[0],
            y: cy - side / 2.0,
            w: side,
            h: side,
        };
        self.glyph(s, (Q_MAGNIFIER, Glyph::Search), at, cx.pal.dim, cx);

        let style = TextStyle::regular(cx.px(QUERY_PX as i32).max(1) as u32);
        let left = cx.geo.text_left() as f32 + cx.shift[0];
        let avail = (field.right - cx.geo.text_left() - cx.px(ROW_PAD)).max(1) as u32;
        let query = cx.view.query.get(cx.text_start..).unwrap_or_default();
        if query.is_empty() {
            self.clear_text(s, T_QUERY);
            let mut dim = cx.pal.text;
            dim[3] *= PLACEHOLDER_ALPHA;
            let style = style.with_max_width(avail);
            self.text(
                s,
                T_PLACEHOLDER,
                PLACEHOLDER,
                style,
                Spot::left(left, cy),
                dim,
                cx,
            );
        } else {
            self.clear_text(s, T_PLACEHOLDER);
            let style = style.with_max_width(avail);
            self.text(
                s,
                T_QUERY,
                query,
                style,
                Spot::left(left, cy),
                cx.pal.text,
                cx,
            );
        }
        self.selection_and_caret(s, cx);
    }

    /// The selected part of the query and the caret.
    fn selection_and_caret(&mut self, s: &mut dyn Surface, cx: &Cx) {
        let field = cx.geo.field();
        let height = cx.px(CARET_H);
        let top = (field.top + (field.height() - height) / 2) as f32 + cx.shift[1];
        match cx.selection {
            Some((a, b)) if b > a => {
                let rect = RectF {
                    x: (cx.geo.text_left() + a) as f32 + cx.shift[0],
                    y: top,
                    w: (b - a) as f32,
                    h: height as f32,
                };
                let colour = cx.pal.plate_of(true);
                self.rect_quad(s, Q_SELECTION, rect, 0, colour, Z_PLATE + 1, cx);
            }
            _ => s.clear_quad(Q_SELECTION),
        }
        match cx.caret {
            Some(r) => self.rect_quad(s, Q_CARET, cx.rect(r), 0, cx.pal.text, Z_CARET, cx),
            None => s.clear_quad(Q_CARET),
        }
    }
}
