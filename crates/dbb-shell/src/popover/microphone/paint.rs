//! Drawing the microphone popover: the plate, the master row, the separators and the current input. The list, the apps that
//! capture and the links are in `paint_rows`.

use dbb_glass::RectF;
use dbb_win::glyph::Glyph;

use super::layout::Target;
use super::slots::{
    glyph_slot, IMAGE_MUTE, MAX_SEPARATORS, QUAD_CHEVRON, QUAD_CURRENT, QUAD_FILL, QUAD_MUTE,
    QUAD_PLATE, QUAD_SEP, QUAD_THUMB, QUAD_TRACK, TEXT_CURRENT, TEXT_CURRENT_DIM, TEXT_PERCENT,
};
use super::view::NO_INPUT;
use super::{accent, faded, px, style, IRect, Microphone};
use crate::glass_window::{GlassWindow, Look};
use crate::popover::volume::devices::{glyph_of, Entry};
use crate::popover::volume::layout::{CHEVRON_ICON, MUTE_ICON, THUMB};
use crate::popover::volume::paint::{paint_slider, solid, text_at, Cx, Slider};
use crate::popover::volume::view::{dim_text, split_room, DIM_GAP};
use crate::popover::{put_text, Z_ICON, Z_MARK, Z_PLATE};

/// The side of a glyph in device pixels.
fn glyph_side(g: Glyph, dpi: u32) -> i32 {
    match g {
        Glyph::ChevronRight | Glyph::ChevronDown => px(CHEVRON_ICON, dpi),
        Glyph::Eye | Glyph::EyeSlash | Glyph::Ignore | Glyph::Restore => px(14, dpi),
        _ => px(style::ICON, dpi),
    }
}

impl Microphone {
    pub(super) fn paint_all(&mut self, win: &mut GlassWindow, glass: RectF, look: &Look) {
        let pal = style::palette(look, &self.hc);
        let (accent, _) = accent(look, &self.hc);
        let cx = Cx {
            origin: [glass.x, glass.y],
            pal,
            accent,
        };
        win.set_glass(0, glass, px(style::RADIUS, self.dpi) as f32);
        let plated = self.plated();
        self.paint_plate(win, &cx, plated);
        self.paint_master(win, &cx, plated);
        self.paint_separators(win, &cx);
        self.paint_current(win, &cx, plated);
        self.paint_list(win, &cx, plated);
        self.paint_users(win, &cx, plated);
        self.paint_links(win, &cx, plated);
    }

    /// The control under the plate: the hovered (or, without a hover, focused) one that does something. The slider has
    /// none: its thumb grows under the pointer and takes the accent when focused or held.
    pub(super) fn plated(&self) -> Option<Target> {
        self.hover
            .or(self.focus)
            .filter(|t| !matches!(t, Target::Track) && self.actionable(*t))
    }

    fn paint_plate(&self, win: &mut GlassWindow, cx: &Cx, plated: Option<Target>) {
        let Some(t) = plated else {
            win.clear_quad(QUAD_PLATE);
            return;
        };
        let down = self.pressed == Some(t);
        win.set_quad(
            QUAD_PLATE,
            solid(
                Z_PLATE,
                self.layout.rect(t).shifted(cx.origin),
                px(style::ROW_RADIUS, self.dpi) as f32,
                cx.pal.plate_of(down),
                None,
            ),
        );
    }

    /// A glyph drawn centred in `bx`, or its slot cleared when the glyph could not be made.
    pub(super) fn put_glyph(
        &mut self,
        win: &mut GlassWindow,
        cx: &Cx,
        quad: usize,
        g: Glyph,
        place: (IRect, [f32; 4], f32),
    ) {
        let (bx, ink, opacity) = place;
        let side = glyph_side(g, self.dpi);
        let image = glyph_slot(g);
        if !self.pics.glyph(win, image, g, side.max(1) as u32) {
            win.clear_quad(quad);
            return;
        }
        let c = bx.centre();
        let s = side as f32;
        let rect = RectF {
            x: cx.origin[0] + c[0] - s / 2.0,
            y: cx.origin[1] + c[1] - s / 2.0,
            w: s,
            h: s,
        };
        let mut q = solid(Z_ICON, rect, 0.0, ink, Some(image));
        q.opacity = opacity;
        win.set_quad(quad, q);
    }

    fn paint_master(&mut self, win: &mut GlassWindow, cx: &Cx, plated: Option<Target>) {
        let dpi = self.dpi;
        let l = self.layout.clone();
        let (percent, muted) = (self.state.percent(), self.state.muted);
        let icon = px(MUTE_ICON, dpi);
        let want = if muted { Glyph::MicMuted } else { Glyph::Mic };
        let ink = if plated == Some(Target::Mute) {
            cx.pal.plate_text
        } else {
            cx.pal.text
        };
        if self.pics.glyph(win, IMAGE_MUTE, want, icon.max(1) as u32) {
            let c = l.mute.centre();
            let s = icon as f32;
            let rect = RectF {
                x: cx.origin[0] + c[0] - s / 2.0,
                y: cx.origin[1] + c[1] - s / 2.0,
                w: s,
                h: s,
            };
            win.set_quad(QUAD_MUTE, solid(Z_ICON, rect, 0.0, ink, Some(IMAGE_MUTE)));
        } else {
            win.clear_quad(QUAD_MUTE);
        }
        let slider = Slider {
            track: l.track,
            percent,
            fill: if muted { cx.pal.dim } else { cx.accent },
            thumb: px(THUMB, dpi),
            raised: self.hover == Some(Target::Track) || self.dragging,
            ring: self.focus == Some(Target::Track) || self.dragging,
            quads: (QUAD_TRACK, QUAD_FILL, QUAD_THUMB),
        };
        paint_slider(win, cx, &slider);
        let label = style::styles(dpi).label;
        let text = format!("{percent}%");
        let (tw, th) = (self.measure)(&text, &label);
        let pr = l.percent;
        put_text(
            win,
            TEXT_PERCENT,
            &text,
            label,
            [
                cx.origin[0] + (pr.x + pr.w - tw) as f32,
                cx.origin[1] + pr.y as f32 + (pr.h - th) as f32 / 2.0,
            ],
            cx.pal.dim,
        );
    }

    fn paint_separators(&self, win: &mut GlassWindow, cx: &Cx) {
        let inset = px(style::ROW_PAD_X, self.dpi);
        for i in 0..MAX_SEPARATORS {
            let Some(sep) = self.layout.separators.get(i) else {
                win.clear_quad(QUAD_SEP + i);
                continue;
            };
            let line = IRect {
                x: sep.x + inset,
                y: sep.y + sep.h / 2,
                w: sep.w - 2 * inset,
                h: px(1, self.dpi).max(1),
            };
            win.set_quad(
                QUAD_SEP + i,
                solid(Z_MARK, line.shifted(cx.origin), 0.0, cx.pal.separator, None),
            );
        }
    }

    /// The name of an input and its dimmed adapter: two texts in the row `row`, the first at glass x `x`.
    pub(super) fn put_pair(
        &self,
        win: &mut GlassWindow,
        cx: &Cx,
        slots: (usize, usize),
        e: &Entry,
        at: (IRect, i32, i32),
        inks: ([f32; 4], [f32; 4]),
    ) {
        let (row, x, room) = at;
        self.put_name_and_dim(win, cx, slots, (&e.main, dim_text(e)), (row, x, room), inks);
    }

    /// A name and a dimmed text after it, split over `room` pixels as the Sound popover splits an output's row.
    pub(super) fn put_name_and_dim(
        &self,
        win: &mut GlassWindow,
        cx: &Cx,
        slots: (usize, usize),
        texts: (&str, Option<String>),
        at: (IRect, i32, i32),
        inks: ([f32; 4], [f32; 4]),
    ) {
        let (row, x, room) = at;
        let (main, dim) = texts;
        let label = style::styles(self.dpi).label;
        let h = (self.measure)("0", &label).1;
        let main_w = (self.measure)(main, &label).0;
        let dim_w = dim.as_ref().map_or(0, |d| (self.measure)(d, &label).0);
        let gap = px(DIM_GAP, self.dpi);
        let (main_room, dim_room) = split_room(room, main_w, dim_w, gap);
        put_text(
            win,
            slots.0,
            main,
            label.with_max_width(main_room.max(1) as u32),
            text_at(cx, row, x, h),
            inks.0,
        );
        match (dim, dim_room) {
            (Some(d), Some(r)) => put_text(
                win,
                slots.1,
                &d,
                label.with_max_width(r.max(1) as u32),
                text_at(cx, row, x + main_w.min(main_room) + gap, h),
                inks.1,
            ),
            _ => win.clear_text(slots.1),
        }
    }

    fn paint_current(&mut self, win: &mut GlassWindow, cx: &Cx, plated: Option<Target>) {
        let dpi = self.dpi;
        let l = self.layout.clone();
        let lit = plated == Some(Target::Current);
        let (ink, dim) = if lit {
            (cx.pal.plate_text, faded(cx.pal.plate_text, 0.7))
        } else {
            (cx.pal.text, cx.pal.dim)
        };
        let inset = px(style::ROW_PAD_X, dpi);
        let lead = px(style::ICON, dpi) + px(style::ICON_GAP, dpi);
        let chevron = if l.expandable {
            l.chevron.w + px(style::ICON_GAP, dpi)
        } else {
            0
        };
        let room = (l.current.w - 2 * inset - lead - chevron).max(1);
        let x = l.current.x + inset + lead;
        match self.view.current.clone() {
            Some(e) => {
                let place = (l.current_glyph, ink, 1.0);
                self.put_glyph(win, cx, QUAD_CURRENT, glyph_of(e.kind), place);
                self.put_pair(
                    win,
                    cx,
                    (TEXT_CURRENT, TEXT_CURRENT_DIM),
                    &e,
                    (l.current, x, room),
                    (ink, dim),
                );
            }
            None => {
                win.clear_quad(QUAD_CURRENT);
                win.clear_text(TEXT_CURRENT_DIM);
                let label = style::styles(dpi).label;
                let h = (self.measure)("0", &label).1;
                put_text(
                    win,
                    TEXT_CURRENT,
                    NO_INPUT,
                    label,
                    text_at(cx, l.current, x, h),
                    dim,
                );
            }
        }
        if l.expandable {
            let g = if self.view.expanded {
                Glyph::ChevronDown
            } else {
                Glyph::ChevronRight
            };
            self.put_glyph(win, cx, QUAD_CHEVRON, g, (l.chevron, dim, 1.0));
        } else {
            win.clear_quad(QUAD_CHEVRON);
        }
    }
}
