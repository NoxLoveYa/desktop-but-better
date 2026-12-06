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
    /// The accent colour: the volume slider's fill and its thumb while it is held.
    pub(super) accent: [f32; 4],
}

/// The ink alpha of the play button's plate at rest (the hover plate is 0.17 or 0.11, a pressed one 1.6 times that).
const REST_PLATE: f32 = 0.11;

/// How much of the ink a disabled control keeps (about 30 %: `Palette::disabled` is 35 % and goes down by this).
const DISABLED_FADE: f32 = 0.86;

impl Ink {
    /// The colour of a glyph: on a plate, plain, dim (off), or about 30 % (disabled).
    pub(super) fn glyph(&self, t: Target, enabled: bool, lit: bool) -> [f32; 4] {
        if self.plated == Some(t) {
            self.pal.plate_text
        } else if !enabled {
            // High contrast keeps the system's gray text as it is.
            let c = self.pal.disabled;
            if c[3] < 1.0 {
                faded(c, DISABLED_FADE)
            } else {
                c
            }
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
        // The snapshot stays in `self`: `enabled`, `present`, `plated` and `shown_ticks` read it while the parts are
        // drawn (without it the plates, the seek band and the glyph colours see an empty popover).
        let Some(snap) = self.snap.clone() else {
            return;
        };
        // `accent.highlights`: the plate under the lit control is the accent, as in the menus.
        let pal = style::menu_palette(look, &self.hc, crate::accent::highlight());
        let ink = Ink {
            origin: [glass.x, glass.y],
            pal,
            plated: self.plated(),
            accent: crate::popover::accent(look, &self.hc).0,
        };
        self.paint_plate(win, ink);
        self.paint_header(win, ink, &snap);
        self.paint_cover(win, ink, &snap);
        self.paint_texts(win, ink, &snap);
        self.paint_seek(win, ink);
        self.paint_transport(win, ink, &snap);
        self.paint_volume(win, ink, &snap);
        self.paint_separators(win, ink);
        self.paint_others(win, ink, &snap);
        self.paint_open(win, ink, &snap);
    }

    /// The plate under the hovered (or focused) control, stronger while the button is down on it, easing in when it
    /// arrives (`ease`); and the play button's resting plate while nothing lights it.
    fn paint_plate(&self, win: &mut GlassWindow, ink: Ink) {
        let (lit, rest) = self.plate_quads(ink);
        match lit {
            Some(quad) => win.set_quad(Q_PLATE, quad),
            None => win.clear_quad(Q_PLATE),
        }
        match rest {
            Some(quad) => win.set_quad(Q_REST, quad),
            None => win.clear_quad(Q_REST),
        }
    }

    /// The two plates (window pixels): the one under the lit control, and the play button's resting plate.
    pub(super) fn plate_quads(&self, ink: Ink) -> (Option<QuadSpec>, Option<QuadSpec>) {
        let lit = ink
            .plated
            .and_then(|t| Some((t, self.layout.rect(t)?)))
            .map(|(t, r)| {
                let now = (self.hooks.now)().ms;
                let opacity = match self.fade {
                    Some(f) if f.target == t && self.pressed != Some(t) => f.opacity(now),
                    _ => 1.0,
                };
                let radius = self.layout.plate_radius(t, self.dpi);
                let colour = ink.pal.plate_of(self.pressed == Some(t));
                let mut quad = solid(Z_PLATE, ink.at(r), radius, colour, None);
                quad.opacity = opacity;
                quad
            });
        let rest = (self.enabled(Target::Play) && ink.plated != Some(Target::Play))
            .then(|| self.layout.rect(Target::Play))
            .flatten()
            .map(|r| {
                let radius = self.layout.plate_radius(Target::Play, self.dpi);
                let colour = faded(ink.pal.text, REST_PLATE);
                solid(Z_PLATE, ink.at(r), radius, colour, None)
            });
        (lit, rest)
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

    /// The seek bar and the times; blank without a timeline that has a length (the layout leaves no row then).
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
