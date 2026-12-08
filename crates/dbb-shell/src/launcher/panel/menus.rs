//! The menu level (§8.3, §6, §7): the context menu of a row or tile, the power menu and the account menu replace the
//! list area of the same glass, one item per `ROW_H`, the selected one on the plate. The items are the session's
//! (`View::menu`); this only draws them.

use dbb_launcher::view::Menu;
use dbb_win::text::TextStyle;

use super::paint::{px, Cx, Painter, Spot, Surface, MAX_MENU, ROW_PAD, TITLE_PX, T_MENU};

impl Painter {
    /// The items of `menu`; how many were drawn.
    pub(super) fn menu(&mut self, s: &mut dyn Surface, menu: &Menu, cx: &Cx) -> usize {
        let style = TextStyle::regular(px(TITLE_PX as i32, cx.dpi).max(1) as u32);
        let pad = px(ROW_PAD, cx.dpi) as f32;
        let items = menu.items.iter().zip(cx.geo.menu_rects());
        let mut n = 0;
        for (j, (item, rect)) in items.enumerate().take(MAX_MENU) {
            let r = cx.rect(*rect);
            let ink = match (item.enabled, menu.selected == Some(j)) {
                (false, _) => cx.pal.disabled,
                (true, true) => cx.pal.plate_text,
                (true, false) => cx.pal.text,
            };
            let style = style.with_max_width((r.w - 2.0 * pad).max(1.0) as u32);
            let spot = Spot::left(r.x + pad, r.y + r.h / 2.0);
            self.text(s, T_MENU + j, &item.label, style, spot, ink, cx);
            n += 1;
        }
        n
    }
}
