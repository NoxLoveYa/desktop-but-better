//! The transport row, the "Other players" list, the separators and the "Open <app>" row of the media popover.

use dbb_win::glyph::Glyph;
use dbb_win::media::{Repeat, Status};
use dbb_win::text::TextStyle;

use super::images::Art;
use super::layout::{Target, DOT, MAX_ROWS, ROW_ART_RADIUS};
use super::model::Snap;
use super::paint::{centred, put_in, solid, Ink};
use super::slots::*;
use super::Media;
use crate::glass_window::GlassWindow;
use crate::menu::style::{self, faded, px};
use crate::popover::{IRect, Z_ICON, Z_MARK};

impl Media {
    pub(super) fn paint_transport(&mut self, win: &mut GlassWindow, ink: Ink, snap: &Snap) {
        let s = snap.session();
        let button = |me: &mut Self, win: &mut GlassWindow, t, quad, image, g, side| {
            let enabled = me.enabled(t);
            me.paint_glyph(
                win,
                ink,
                t,
                (quad, image),
                (g, side),
                ink.glyph(t, enabled, true),
            );
        };
        button(
            self,
            win,
            Target::Previous,
            Q_PREVIOUS,
            I_PREVIOUS,
            Glyph::MediaPrevious,
            GLYPH_SKIP,
        );
        button(
            self,
            win,
            Target::Next,
            Q_NEXT,
            I_NEXT,
            Glyph::MediaNext,
            GLYPH_SKIP,
        );
        let (image, g) = if s.status == Status::Playing {
            (I_PAUSE, Glyph::MediaPause)
        } else {
            (I_PLAY, Glyph::MediaPlay)
        };
        button(self, win, Target::Play, Q_PLAY, image, g, GLYPH_PLAY);
        // Shuffle and repeat: absent, not dimmed, when the app does not enable them.
        let shuffle = self.present(Target::Shuffle);
        let on = s.shuffle == Some(true);
        let colour = ink.glyph(Target::Shuffle, self.enabled(Target::Shuffle), on);
        self.paint_mode(
            win,
            ink,
            shuffle.then_some(on),
            (Target::Shuffle, Q_SHUFFLE, I_SHUFFLE, Glyph::Shuffle),
            colour,
        );
        let repeat = self.present(Target::Repeat);
        let on = matches!(s.repeat, Some(Repeat::List | Repeat::Track));
        let (image, g) = if s.repeat == Some(Repeat::Track) {
            (I_REPEAT_ONE, Glyph::RepeatOne)
        } else {
            (I_REPEAT, Glyph::Repeat)
        };
        let colour = ink.glyph(Target::Repeat, self.enabled(Target::Repeat), on);
        self.paint_mode(
            win,
            ink,
            repeat.then_some(on),
            (Target::Repeat, Q_REPEAT, image, g),
            colour,
        );
    }

    /// Shuffle or repeat: `lit` is `None` when the control is absent, else whether it is on (the dot under the glyph).
    pub(super) fn paint_mode(
        &mut self,
        win: &mut GlassWindow,
        ink: Ink,
        lit: Option<bool>,
        (t, quad, image, g): (Target, usize, usize, Glyph),
        colour: [f32; 4],
    ) {
        let dot = quad + 1;
        let Some(lit) = lit else {
            win.clear_quad(quad);
            win.clear_quad(dot);
            return;
        };
        self.paint_glyph(win, ink, t, (quad, image), (g, GLYPH_MODE), colour);
        let Some(r) = self.layout.rect(t) else { return };
        if lit {
            let (side, c) = (px(DOT, self.dpi) as f32, r.centre());
            let below =
                c[1] + (px(GLYPH_MODE, self.dpi) as f32 + side) / 2.0 + px(2, self.dpi) as f32;
            let rect = centred(ink.origin, [c[0], below], side, side);
            win.set_quad(dot, solid(Z_ICON, rect, side / 2.0, ink.pal.text, None));
        } else {
            win.clear_quad(dot);
        }
    }

    /// Glyph `g` of `side` (100 % scale) centred in the box of `t`.
    pub(super) fn paint_glyph(
        &mut self,
        win: &mut GlassWindow,
        ink: Ink,
        t: Target,
        (quad, image): (usize, usize),
        (g, side): (Glyph, i32),
        colour: [f32; 4],
    ) {
        let Some(r) = self.layout.rect(t) else { return };
        let side = px(side, self.dpi).max(1) as u32;
        if !self.glyph_pic(win, image, g, side) {
            win.clear_quad(quad);
            return;
        }
        let rect = centred(ink.origin, r.centre(), side as f32, side as f32);
        win.set_quad(quad, solid(Z_ICON, rect, 0.0, colour, Some(image)));
    }

    pub(super) fn paint_separators(&mut self, win: &mut GlassWindow, ink: Ink) {
        let inset = px(super::layout::INSET, self.dpi);
        for i in 0..2 {
            let Some(sep) = self.layout.separators.get(i) else {
                win.clear_quad(Q_SEPARATOR + i);
                continue;
            };
            let line = IRect {
                x: inset,
                y: sep.y + sep.h / 2,
                w: sep.w - 2 * inset,
                h: px(1, self.dpi).max(1),
            };
            win.set_quad(
                Q_SEPARATOR + i,
                solid(Z_MARK, ink.at(line), 0.0, ink.pal.separator, None),
            );
        }
    }

    pub(super) fn paint_others(&mut self, win: &mut GlassWindow, ink: Ink, snap: &Snap) {
        let header = TextStyle::semibold(px(12, self.dpi).max(1) as u32);
        match self.layout.others_header {
            Some(r) => put_in(win, ink, T_OTHERS, OTHERS_HEADER, header, r, ink.pal.dim),
            None => win.clear_text(T_OTHERS),
        }
        for i in 0..MAX_ROWS {
            match snap.others.get(i) {
                Some(other) => self.paint_row(win, ink, i, other),
                None => {
                    for q in [Q_ROW_BG, Q_ROW_ART, Q_ROW_PLAY] {
                        win.clear_quad(q + i);
                    }
                    win.clear_text(T_ROW_TITLE + i);
                    win.clear_text(T_ROW_SUB + i);
                }
            }
        }
    }

    pub(super) fn paint_row(
        &mut self,
        win: &mut GlassWindow,
        ink: Ink,
        i: usize,
        other: &super::model::Other,
    ) {
        let dpi = self.dpi;
        let (row, play) = (self.layout.rows[i], self.layout.row_play[i]);
        let s = &other.session;
        let cover = s
            .cover
            .as_ref()
            .and_then(|c| Some((c.hash, c.small.as_ref()?)));
        let art = Art {
            rect: self.layout.row_art[i],
            radius: ROW_ART_RADIUS,
            plate: Some(Q_ROW_BG + i),
            cover,
            icon: other.source.icon.as_ref(),
            icon_px: ICON_ROW,
            note_px: NOTE_ROW,
            quad: Q_ROW_ART + i,
            image: I_ROW_ART + i,
        };
        self.paint_art(win, ink, art);
        let x = px(50, dpi);
        let w = (play.x - px(8, dpi) - x).max(1);
        let title = if s.title.is_empty() {
            &other.source.name
        } else {
            &s.title
        };
        let line = |y: i32, h: i32| IRect {
            x,
            y: row.y + px(y, dpi),
            w,
            h: px(h, dpi),
        };
        let (name, sub) = (
            TextStyle::regular(px(13, dpi).max(1) as u32),
            TextStyle::regular(px(11, dpi).max(1) as u32),
        );
        put_in(
            win,
            ink,
            T_ROW_TITLE + i,
            title,
            name,
            line(4, 18),
            ink.pal.text,
        );
        let subtitle = super::rules::row_subtitle(&other.source.name, s.status);
        put_in(
            win,
            ink,
            T_ROW_SUB + i,
            &subtitle,
            sub,
            line(22, 14),
            faded(ink.pal.text, 0.76),
        );
        let (image, g) = if s.status == Status::Playing {
            (I_ROW_PAUSE, Glyph::MediaPause)
        } else {
            (I_ROW_PLAY, Glyph::MediaPlay)
        };
        let t = Target::RowPlay(i);
        let colour = ink.glyph(t, self.enabled(t), true);
        self.paint_glyph(win, ink, t, (Q_ROW_PLAY + i, image), (g, GLYPH_ROW), colour);
    }

    pub(super) fn paint_open(&mut self, win: &mut GlassWindow, ink: Ink, snap: &Snap) {
        let o = self.layout.open;
        let x = px(super::layout::INSET, self.dpi);
        let room = IRect {
            x,
            w: o.x + o.w - x - px(8, self.dpi),
            ..o
        };
        let style = TextStyle::regular(px(style::LABEL_PX as i32, self.dpi).max(1) as u32);
        let colour = if ink.plated == Some(Target::Open) {
            ink.pal.plate_text
        } else {
            ink.pal.text
        };
        put_in(
            win,
            ink,
            T_OPEN,
            &format!("Open {}", snap.source.name),
            style,
            room,
            colour,
        );
    }
}
