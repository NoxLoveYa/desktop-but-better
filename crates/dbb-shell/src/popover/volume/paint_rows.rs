//! Drawing the rows of the Sound popover under the current output: the list of outputs, the apps and the links.

use dbb_glass::RectF;
use dbb_win::glyph::Glyph;

use super::apps::{AppRow, NO_APPS};
use super::devices::{glyph_of, ListRow, RowKind};
use super::layout::{AppBox, ListBox, APP_ICON, APP_THUMB};
use super::paint::{paint_slider, solid, text_at, Cx, Slider};
use super::slots::{
    IMAGE_APP, MAX_APP_SLOTS, MAX_LIST, QUAD_APP_FILL, QUAD_APP_ICON, QUAD_APP_THUMB,
    QUAD_APP_TRACK, QUAD_LIST_BTN, QUAD_LIST_GLYPH, TEXT_APP_NAME, TEXT_APP_PERCENT, TEXT_APP_TAG,
    TEXT_EMPTY, TEXT_HEADER, TEXT_LIST, TEXT_MIXER, TEXT_SETTINGS,
};
use super::view::mixer_text;
use super::{faded, px, style, Drag, GlassWindow, Target, Volume, APPS_HEADER, SETTINGS_LABEL};
use crate::popover::{put_text, Z_ICON};

/// The ink of a list row's text at rest.
fn rest_ink(kind: RowKind, cx: &Cx) -> [f32; 4] {
    match kind {
        RowKind::Device | RowKind::More => cx.pal.text,
        _ => cx.pal.dim,
    }
}

impl Volume {
    /// The rows under the current output.
    pub(super) fn paint_list(&mut self, win: &mut GlassWindow, cx: &Cx, plated: Option<Target>) {
        let rows = self.view.list.clone();
        let boxes = self.layout.list.clone();
        for i in 0..MAX_LIST {
            match (rows.get(i), boxes.get(i)) {
                (Some(row), Some(b)) => self.paint_list_row(win, cx, (i, row, b), plated),
                _ => {
                    win.clear_quad(QUAD_LIST_GLYPH + i);
                    win.clear_quad(QUAD_LIST_BTN + i);
                    win.clear_text(TEXT_LIST + 2 * i);
                    win.clear_text(TEXT_LIST + 2 * i + 1);
                }
            }
        }
    }

    fn paint_list_row(
        &mut self,
        win: &mut GlassWindow,
        cx: &Cx,
        row: (usize, &ListRow, &ListBox),
        plated: Option<Target>,
    ) {
        let (i, r, b) = row;
        let dpi = self.dpi;
        let lit = matches!(plated, Some(Target::List(j) | Target::ListButton(j)) if j == i);
        let ink = if lit {
            cx.pal.plate_text
        } else {
            rest_ink(r.kind, cx)
        };
        let dim = if lit {
            faded(cx.pal.plate_text, 0.7)
        } else {
            cx.pal.dim
        };
        let inset = px(style::ROW_PAD_X, dpi);
        let x = b.glyph.x + b.glyph.w + px(style::ICON_GAP, dpi);
        let has_button = super::layout::has_button(r.kind);
        let button_room = if has_button {
            b.button.w + px(8, dpi)
        } else {
            0
        };
        let room = (b.row.x + b.row.w - inset - x - button_room).max(1);
        let slots = (TEXT_LIST + 2 * i, TEXT_LIST + 2 * i + 1);
        match &r.entry {
            Some(e) => {
                self.put_glyph(
                    win,
                    cx,
                    QUAD_LIST_GLYPH + i,
                    glyph_of(e.kind),
                    (b.glyph, ink, 1.0),
                );
                self.put_pair(win, cx, slots, e, (b.row, x, room), (ink, dim));
            }
            None => {
                win.clear_quad(QUAD_LIST_GLYPH + i);
                win.clear_text(slots.1);
                let label = style::styles(dpi).label;
                let h = (self.measure)("0", &label).1;
                put_text(
                    win,
                    slots.0,
                    &r.text,
                    label.with_max_width(room as u32),
                    text_at(cx, b.row, x, h),
                    ink,
                );
            }
        }
        self.paint_hide_button(win, cx, (i, r.kind, b), (lit, dim));
    }

    /// The hide button (`EyeSlash`) of an output's row, or the show-again button (`Eye`) of a hidden one: only while the
    /// pointer is on the row or it has the focus.
    fn paint_hide_button(
        &mut self,
        win: &mut GlassWindow,
        cx: &Cx,
        row: (usize, RowKind, &ListBox),
        look: (bool, [f32; 4]),
    ) {
        let (i, kind, b) = row;
        let (lit, dim) = look;
        let here = matches!(self.hover, Some(Target::List(j) | Target::ListButton(j)) if j == i)
            || self.focus == Some(Target::List(i));
        if !here || !super::layout::has_button(kind) {
            win.clear_quad(QUAD_LIST_BTN + i);
            return;
        }
        let g = if kind == RowKind::Device {
            Glyph::EyeSlash
        } else {
            Glyph::Eye
        };
        let ink = if self.hover == Some(Target::ListButton(i)) {
            if lit {
                cx.pal.plate_text
            } else {
                cx.pal.text
            }
        } else {
            dim
        };
        self.put_glyph(win, cx, QUAD_LIST_BTN + i, g, (b.button, ink, 1.0));
    }

    /// The Apps section: its header and one row per app, or the line that says nothing plays.
    pub(super) fn paint_apps(&mut self, win: &mut GlassWindow, cx: &Cx) {
        let dpi = self.dpi;
        let s = style::styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi);
        let rows = self.view.apps.clone().unwrap_or_default();
        let boxes = self.layout.apps.clone();
        if let Some(h) = self.layout.apps_header {
            let th = (self.measure)("0", &s.header).1;
            put_text(
                win,
                TEXT_HEADER,
                APPS_HEADER,
                s.header,
                text_at(cx, h, h.x + inset, th),
                cx.pal.dim,
            );
        } else {
            win.clear_text(TEXT_HEADER);
        }
        match self.layout.apps_empty {
            Some(e) => {
                let th = (self.measure)("0", &s.label).1;
                put_text(
                    win,
                    TEXT_EMPTY,
                    NO_APPS,
                    s.label,
                    text_at(cx, e, e.x + inset, th),
                    cx.pal.dim,
                );
            }
            None => win.clear_text(TEXT_EMPTY),
        }
        for i in 0..MAX_APP_SLOTS {
            match (rows.get(i), boxes.get(i)) {
                (Some(r), Some(b)) => self.paint_app_row(win, cx, (i, r, b)),
                _ => clear_app_slots(win, i),
            }
        }
    }

    fn paint_app_row(&mut self, win: &mut GlassWindow, cx: &Cx, row: (usize, &AppRow, &AppBox)) {
        let (i, r, b) = row;
        let dpi = self.dpi;
        let s = style::styles(dpi);
        let quiet = r.muted || r.gone;
        self.paint_app_icon(win, cx, row, if quiet { 0.4 } else { 1.0 });
        let (label_h, hint_h) = (
            (self.measure)("0", &s.label).1,
            (self.measure)("0", &s.hint).1,
        );
        let ink = if r.gone { cx.pal.dim } else { cx.pal.text };
        put_text(
            win,
            TEXT_APP_NAME + i,
            &r.name,
            s.label.with_max_width(b.name.w.max(1) as u32),
            text_at(cx, b.name, b.name.x, label_h),
            ink,
        );
        let text = format!("{}%", r.percent());
        let tw = (self.measure)(&text, &s.label).0;
        put_text(
            win,
            TEXT_APP_PERCENT + i,
            &text,
            s.label,
            text_at(cx, b.percent, b.percent.x + b.percent.w - tw, label_h),
            cx.pal.dim,
        );
        match (&r.on, b.tag) {
            (Some(tag), Some(t)) => put_text(
                win,
                TEXT_APP_TAG + i,
                tag,
                s.hint.with_max_width(t.w as u32),
                text_at(cx, t, t.x, hint_h),
                cx.pal.dim,
            ),
            _ => win.clear_text(TEXT_APP_TAG + i),
        }
        let held = matches!(&self.dragging, Some(Drag::App(k)) if *k == r.key);
        let slider = Slider {
            track: b.track,
            percent: r.percent(),
            fill: if quiet { cx.pal.disabled } else { cx.accent },
            thumb: px(APP_THUMB, dpi),
            raised: self.hover == Some(Target::AppTrack(i)) || held,
            ring: self.focus == Some(Target::AppTrack(i)) || held,
            quads: (QUAD_APP_TRACK + i, QUAD_APP_FILL + i, QUAD_APP_THUMB + i),
        };
        paint_slider(win, cx, &slider);
    }

    /// The app's icon in its plate; a muted app's is at 40 %. A disc stands in until the icon arrives.
    fn paint_app_icon(
        &mut self,
        win: &mut GlassWindow,
        cx: &Cx,
        row: (usize, &AppRow, &AppBox),
        opacity: f32,
    ) {
        let (i, r, b) = row;
        let quad = QUAD_APP_ICON + i;
        let side = px(APP_ICON, self.dpi);
        if r.system {
            let ink = if self.plated() == Some(Target::AppMute(i)) {
                cx.pal.plate_text
            } else {
                cx.pal.text
            };
            self.put_glyph(win, cx, quad, Glyph::Speaker1, (b.plate, ink, opacity));
            return;
        }
        let ready = r
            .icon
            .as_ref()
            .and_then(|t| self.pics.icon(win, IMAGE_APP + i, t, side.max(1) as u32));
        let c = b.plate.centre();
        let (w, h, image, fill, radius) = match ready {
            Some((w, h)) => (w as f32, h as f32, Some(IMAGE_APP + i), [1.0; 4], 0.0),
            None => (
                side as f32,
                side as f32,
                None,
                faded(cx.pal.text, 0.22),
                side as f32 / 2.0,
            ),
        };
        let rect = RectF {
            x: cx.origin[0] + c[0] - w / 2.0,
            y: cx.origin[1] + c[1] - h / 2.0,
            w,
            h,
        };
        let mut q = solid(Z_ICON, rect, radius, fill, image);
        q.opacity = opacity;
        win.set_quad(quad, q);
    }

    /// "Volume mixer…" (when there is one) and "Sound settings…".
    pub(super) fn paint_links(&mut self, win: &mut GlassWindow, cx: &Cx, plated: Option<Target>) {
        let dpi = self.dpi;
        let label = style::styles(dpi).label;
        let h = (self.measure)("0", &label).1;
        let inset = px(style::ROW_PAD_X, dpi);
        let room = (self.layout.w - 2 * (px(style::PAD, dpi) + inset)).max(1) as u32;
        let ink = |t: Target| {
            if plated == Some(t) {
                cx.pal.plate_text
            } else {
                cx.pal.text
            }
        };
        match self.layout.mixer {
            Some(m) => put_text(
                win,
                TEXT_MIXER,
                &mixer_text(self.view.apps_more),
                label.with_max_width(room),
                text_at(cx, m, m.x + inset, h),
                ink(Target::Mixer),
            ),
            None => win.clear_text(TEXT_MIXER),
        }
        let s = self.layout.settings;
        put_text(
            win,
            TEXT_SETTINGS,
            SETTINGS_LABEL,
            label.with_max_width(room),
            text_at(cx, s, s.x + inset, h),
            ink(Target::Settings),
        );
    }
}

fn clear_app_slots(win: &mut GlassWindow, i: usize) {
    for q in [QUAD_APP_ICON, QUAD_APP_TRACK, QUAD_APP_FILL, QUAD_APP_THUMB] {
        win.clear_quad(q + i);
    }
    for t in [TEXT_APP_NAME, TEXT_APP_PERCENT, TEXT_APP_TAG] {
        win.clear_text(t + i);
    }
}
