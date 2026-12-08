//! The footer (§8.1): the account disc and name on the left, the "Windows Start" and power buttons on the right; the
//! power glyph carries an accent dot while updates are pending.

use dbb_glass::RectF;
use dbb_launcher::layout::RectI;
use dbb_launcher::view::{Focus, FooterItem};
use dbb_win::glyph::Glyph;
use dbb_win::text::TextStyle;

use super::metrics::{DISC, DOT, FOOTER_GLYPH, FOOTER_NAME_PX, INITIALS_PX, ROW_PAD};
use super::{
    Cx, Painter, Spot, Surface, Q_DISC, Q_DOT, Q_POWER, Q_START, T_INITIALS, T_NAME, Z_CARET,
};
use crate::launcher::panel::fieldview::initials;

/// Space between the disc and the name, design px.
const NAME_GAP: i32 = 10;

impl Painter {
    pub(super) fn footer(&mut self, s: &mut dyn Surface, cx: &Cx) {
        self.account(s, cx);
        let lit = |item| cx.view.focus == Some(Focus::Footer(item));
        let ink = |item| {
            if lit(item) {
                cx.pal.plate_text
            } else {
                cx.pal.text
            }
        };
        let start = cx.geo.footer_rect(FooterItem::WindowsStart);
        self.centred_glyph(
            s,
            (Q_START, Glyph::Windows),
            start,
            ink(FooterItem::WindowsStart),
            cx,
        );
        let power = cx.geo.footer_rect(FooterItem::Power);
        self.centred_glyph(s, (Q_POWER, Glyph::Quit), power, ink(FooterItem::Power), cx);
        self.update_dot(s, power, cx);
    }

    fn centred_glyph(
        &mut self,
        s: &mut dyn Surface,
        slot_glyph: (usize, Glyph),
        plate: RectI,
        ink: [f32; 4],
        cx: &Cx,
    ) {
        let side = cx.px(FOOTER_GLYPH) as f32;
        let r = cx.rect(plate);
        let at = RectF {
            x: r.x + (r.w - side) / 2.0,
            y: r.y + (r.h - side) / 2.0,
            w: side,
            h: side,
        };
        self.glyph(s, slot_glyph, at, ink, cx);
    }

    /// The disc with the initials and the display name.
    fn account(&mut self, s: &mut dyn Surface, cx: &Cx) {
        let area = cx.rect(cx.geo.footer_rect(FooterItem::Account));
        let lit = cx.view.focus == Some(Focus::Footer(FooterItem::Account));
        let ink = if lit { cx.pal.plate_text } else { cx.pal.text };
        let side = cx.px(DISC) as f32;
        let pad = cx.px(ROW_PAD) as f32 / 2.0;
        let disc = RectF {
            x: area.x + pad,
            y: area.y + (area.h - side) / 2.0,
            w: side,
            h: side,
        };
        let fill = cx.pal.plate_of(true);
        self.rect_quad(
            s,
            Q_DISC,
            disc,
            (side / 2.0) as i32,
            fill,
            super::Z_PLATE + 1,
            cx,
        );
        let small = TextStyle::semibold(cx.px(INITIALS_PX as i32).max(1) as u32);
        let centre = Spot::centre(disc.x + side / 2.0, disc.y + side / 2.0);
        self.text(
            s,
            T_INITIALS,
            &initials(&cx.view.user),
            small,
            centre,
            ink,
            cx,
        );
        let x = disc.x + side + cx.px(NAME_GAP) as f32;
        let avail = (area.x + area.w - x - pad).max(1.0) as u32;
        let style =
            TextStyle::regular(cx.px(FOOTER_NAME_PX as i32).max(1) as u32).with_max_width(avail);
        self.text(
            s,
            T_NAME,
            &cx.view.user,
            style,
            Spot::left(x, area.y + area.h / 2.0),
            ink,
            cx,
        );
    }

    /// The accent dot on the power glyph while updates are pending.
    fn update_dot(&mut self, s: &mut dyn Surface, power: RectI, cx: &Cx) {
        if !cx.view.updates_pending {
            s.clear_quad(Q_DOT);
            return;
        }
        let side = cx.px(DOT) as f32;
        let r = cx.rect(power);
        let [red, green, blue] = crate::accent::rgb();
        let dot = RectF {
            x: r.x + r.w - side - cx.px(4) as f32,
            y: r.y + cx.px(4) as f32,
            w: side,
            h: side,
        };
        self.rect_quad(
            s,
            Q_DOT,
            dot,
            (side / 2.0) as i32,
            [red, green, blue, 1.0],
            Z_CARET,
            cx,
        );
    }
}
