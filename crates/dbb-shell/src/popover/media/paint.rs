//! Drawing the media popover: quads, images and text on the popover's glass window.

use dbb_glass::{Fill, RectF};
use dbb_win::text::TextStyle;

use super::images::Art;
use super::layout::{Target, COVER_RADIUS, KNOB};
use super::model::Snap;
use super::slots::*;
use super::Media;
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::media::timeline::{clock_text, fraction, remaining_text};
use crate::menu::style::{self, faded, px, Palette};
use crate::popover::{measure, put_text, IRect, Z_ICON, Z_MARK, Z_PLATE};

/// What one paint shares: where the glass is in the window, the colours, and the target that has the plate.
#[derive(Clone, Copy)]
pub(super) struct Ink {
    pub(super) origin: [f32; 2],
    pub(super) pal: Palette,
    pub(super) plated: Option<Target>,
}

impl Ink {
    /// The colour of a glyph: on a plate, plain, dim (off), or 35 % (disabled).
    pub(super) fn glyph(&self, t: Target, enabled: bool, lit: bool) -> [f32; 4] {
        if self.plated == Some(t) {
            self.pal.plate_text
        } else if !enabled {
            self.pal.disabled
        } else if lit {
            self.pal.text
        } else {
            self.pal.dim
        }
    }

    pub(super) fn at(&self, r: IRect) -> RectF {
        r.shifted(self.origin)
    }
}

pub(super) fn solid(
    z: i32,
    rect: RectF,
    radius: f32,
    fill: [f32; 4],
    image: Option<usize>,
) -> QuadSpec {
    QuadSpec {
        z,
        rect,
        radius,
        fill: Fill::Solid(fill),
        image,
        opacity: 1.0,
    }
}

/// A box of `side` centred on `c` (glass pixels), in window pixels.
pub(super) fn centred(origin: [f32; 2], c: [f32; 2], w: f32, h: f32) -> RectF {
    RectF {
        x: origin[0] + c[0] - w / 2.0,
        y: origin[1] + c[1] - h / 2.0,
        w,
        h,
    }
}

impl Media {
    pub(super) fn paint_all(&mut self, win: &mut GlassWindow, glass: RectF, look: &Look) {
        win.set_glass(0, glass, px(style::RADIUS, self.dpi) as f32);
        let Some(snap) = self.snap.take() else { return };
        let pal = style::palette(look, &self.hc);
        let plated = self
            .hover
            .or(self.focus)
            .filter(|t| *t != Target::Seek && self.enabled(*t));
        let ink = Ink {
            origin: [glass.x, glass.y],
            pal,
            plated,
        };
        self.paint_plate(win, ink);
        self.paint_header(win, ink, &snap);
        self.paint_cover(win, ink, &snap);
        self.paint_texts(win, ink, &snap);
        self.paint_seek(win, ink);
        self.paint_transport(win, ink, &snap);
        self.paint_separators(win, ink);
        self.paint_others(win, ink, &snap);
        self.paint_open(win, ink, &snap);
        self.snap = Some(snap);
    }

    /// The plate under the hovered (or focused) control, stronger while the button is down on it.
    fn paint_plate(&self, win: &mut GlassWindow, ink: Ink) {
        let rect = ink.plated.and_then(|t| Some((t, self.layout.rect(t)?)));
        match rect {
            Some((t, r)) => {
                let colour = ink.pal.plate_of(self.pressed == Some(t));
                win.set_quad(
                    Q_PLATE,
                    solid(
                        Z_PLATE,
                        ink.at(r),
                        self.layout.plate_radius(t, self.dpi),
                        colour,
                        None,
                    ),
                );
            }
            None => win.clear_quad(Q_PLATE),
        }
    }

    fn paint_header(&mut self, win: &mut GlassWindow, ink: Ink, snap: &Snap) {
        let art = Art {
            rect: self.layout.icon,
            radius: 0,
            plate: None,
            cover: None,
            icon: snap.source.icon.as_ref(),
            icon_px: ICON_HEADER,
            note_px: ICON_HEADER,
            quad: Q_HEADER_ICON,
            image: I_HEADER,
        };
        self.paint_art(win, ink, art);
        let style = TextStyle::regular(px(12, self.dpi).max(1) as u32);
        put_in(
            win,
            ink,
            T_NAME,
            &snap.source.name,
            style,
            self.layout.name,
            faded(ink.pal.text, 0.76),
        );
    }

    fn paint_cover(&mut self, win: &mut GlassWindow, ink: Ink, snap: &Snap) {
        let cover = snap
            .session()
            .cover
            .as_ref()
            .and_then(|c| Some((c.hash, c.big.as_ref()?)));
        let art = Art {
            rect: self.layout.cover,
            radius: COVER_RADIUS,
            plate: Some(Q_COVER_BG),
            cover,
            icon: snap.source.icon.as_ref(),
            icon_px: ICON_BIG,
            note_px: NOTE_BIG,
            quad: Q_COVER,
            image: I_COVER,
        };
        self.paint_art(win, ink, art);
    }

    fn paint_texts(&mut self, win: &mut GlassWindow, ink: Ink, snap: &Snap) {
        let s = snap.session();
        let l = &self.layout;
        let dpi = self.dpi;
        let semibold = TextStyle::semibold(px(TITLE_PX as i32, dpi).max(1) as u32);
        let regular = |size: u32| TextStyle::regular(px(size as i32, dpi).max(1) as u32);
        put_in(
            win,
            ink,
            T_TITLE,
            snap.title(),
            semibold,
            l.title,
            ink.pal.text,
        );
        put_in(
            win,
            ink,
            T_ARTIST,
            &s.artist,
            regular(ARTIST_PX),
            l.artist,
            faded(ink.pal.text, 0.76),
        );
        put_in(
            win,
            ink,
            T_ALBUM,
            &s.album,
            regular(ALBUM_PX),
            l.album,
            ink.pal.dim,
        );
    }

    /// The seek bar and the times; blank without a timeline that has a length (the row keeps its height).
    fn paint_seek(&mut self, win: &mut GlassWindow, ink: Ink) {
        let Some((t, ticks)) = self.shown_ticks() else {
            for q in [Q_TRACK, Q_FILL, Q_KNOB] {
                win.clear_quad(q);
            }
            win.clear_text(T_ELAPSED);
            win.clear_text(T_REMAINING);
            return;
        };
        let tr = self.layout.track;
        let part = fraction(&t, ticks);
        let radius = tr.h as f32 / 2.0;
        win.set_quad(
            Q_TRACK,
            solid(Z_MARK, ink.at(tr), radius, faded(ink.pal.text, 0.24), None),
        );
        let fill = tr.w as f32 * part;
        if fill > 0.0 {
            let rect = RectF {
                w: fill,
                ..ink.at(tr)
            };
            win.set_quad(Q_FILL, solid(Z_MARK + 1, rect, radius, ink.pal.text, None));
        } else {
            win.clear_quad(Q_FILL);
        }
        let knob = self.enabled(Target::Seek)
            && (self.hover == Some(Target::Seek)
                || self.focus == Some(Target::Seek)
                || self.drag.is_some());
        if knob {
            let side = px(KNOB, self.dpi) as f32;
            let c = [tr.x as f32 + fill, tr.y as f32 + tr.h as f32 / 2.0];
            let rect = centred(ink.origin, c, side, side);
            win.set_quad(Q_KNOB, solid(Z_ICON, rect, side / 2.0, ink.pal.text, None));
        } else {
            win.clear_quad(Q_KNOB);
        }
        let style = TextStyle::regular(px(TIME_PX as i32, self.dpi).max(1) as u32);
        let colour = faded(ink.pal.text, 0.76);
        let (elapsed, left) = (clock_text(ticks - t.start), remaining_text(ticks, t.end));
        put_in(
            win,
            ink,
            T_ELAPSED,
            &elapsed,
            style,
            self.layout.elapsed,
            colour,
        );
        let w = measure(&left, &style).0;
        let r = self.layout.remaining;
        let right = IRect {
            x: r.x + r.w - w,
            w,
            ..r
        };
        put_in(win, ink, T_REMAINING, &left, style, right, colour);
    }
}

/// Text slot `slot` at the left of `r`, centred on its height; cut with an ellipsis at its width.
pub(super) fn put_in(
    win: &mut GlassWindow,
    ink: Ink,
    slot: usize,
    s: &str,
    style: TextStyle,
    r: IRect,
    colour: [f32; 4],
) {
    let h = measure("0", &style).1;
    let origin = [
        ink.origin[0] + r.x as f32,
        ink.origin[1] + r.y as f32 + ((r.h - h) as f32 / 2.0).floor(),
    ];
    put_text(
        win,
        slot,
        s,
        style.with_max_width(r.w.max(1) as u32),
        origin,
        colour,
    );
}
