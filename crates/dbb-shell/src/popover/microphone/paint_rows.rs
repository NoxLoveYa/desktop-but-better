//! Drawing the rows of the microphone popover under the current input: the list of inputs, the apps that capture and the
//! links.

use dbb_glass::RectF;
use dbb_win::glyph::Glyph;

use super::layout::{answers, Target, UserBox};
use super::slots::{
    IMAGE_USER, MAX_LIST, MAX_USERS, QUAD_LIST_BTN, QUAD_LIST_GLYPH, QUAD_USER_BTN, QUAD_USER_ICON,
    TEXT_EMPTY, TEXT_HEADER, TEXT_LIST, TEXT_PRIVACY, TEXT_SOUND, TEXT_USER_DIM, TEXT_USER_NAME,
};
use super::users::{UserRow, IN_USE, NO_USERS};
use super::{faded, px, style, GlassWindow, Microphone, PRIVACY_LABEL, SOUND_LABEL};
use crate::popover::put_text;
use crate::popover::volume::devices::{glyph_of, ListRow, RowKind};
use crate::popover::volume::layout::{has_button, ListBox};
use crate::popover::volume::paint::{solid, text_at, Cx};
use crate::popover::Z_ICON;

/// The ink of a list row's text at rest.
fn rest_ink(kind: RowKind, cx: &Cx) -> [f32; 4] {
    match kind {
        RowKind::Device | RowKind::More => cx.pal.text,
        _ => cx.pal.dim,
    }
}

impl Microphone {
    /// The rows under the current input.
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
        let button_room = if has_button(r.kind) {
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

    /// The hide button (`EyeSlash`) of an input's row, or the show-again button (`Eye`) of a hidden one: only while the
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
        if !here || !has_button(kind) || !answers(kind) {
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

    /// The "In use" section: its header and one row per app, or the line that says none.
    pub(super) fn paint_users(&mut self, win: &mut GlassWindow, cx: &Cx, plated: Option<Target>) {
        let dpi = self.dpi;
        let s = style::styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi);
        let header = self.layout.header;
        let th = (self.measure)("0", &s.header).1;
        put_text(
            win,
            TEXT_HEADER,
            IN_USE,
            s.header,
            text_at(cx, header, header.x + inset, th),
            cx.pal.dim,
        );
        match self.layout.empty {
            Some(e) => {
                let h = (self.measure)("0", &s.label).1;
                put_text(
                    win,
                    TEXT_EMPTY,
                    NO_USERS,
                    s.label,
                    text_at(cx, e, e.x + inset, h),
                    cx.pal.dim,
                );
            }
            None => win.clear_text(TEXT_EMPTY),
        }
        let rows = self.view.users.clone();
        let boxes = self.layout.users.clone();
        for i in 0..MAX_USERS {
            match (rows.get(i), boxes.get(i)) {
                (Some(r), Some(b)) => self.paint_user_row(win, cx, (i, r, b), plated),
                _ => {
                    win.clear_quad(QUAD_USER_ICON + i);
                    win.clear_quad(QUAD_USER_BTN + i);
                    win.clear_text(TEXT_USER_NAME + i);
                    win.clear_text(TEXT_USER_DIM + i);
                }
            }
        }
    }

    fn paint_user_row(
        &mut self,
        win: &mut GlassWindow,
        cx: &Cx,
        row: (usize, &UserRow, &UserBox),
        plated: Option<Target>,
    ) {
        let (i, r, b) = row;
        let dpi = self.dpi;
        let lit = matches!(plated, Some(Target::User(j) | Target::UserButton(j)) if j == i);
        let (ink, dim) = match (lit, r.ignored) {
            (true, _) => (cx.pal.plate_text, faded(cx.pal.plate_text, 0.7)),
            (false, true) => (cx.pal.dim, cx.pal.dim),
            (false, false) => (cx.pal.text, cx.pal.dim),
        };
        self.paint_user_icon(win, cx, (i, r, b), if r.ignored { 0.4 } else { 1.0 });
        let inset = px(style::ROW_PAD_X, dpi);
        let x = b.icon.x + b.icon.w + px(style::ICON_GAP, dpi);
        let button_room = if b.has_button {
            b.button.w + px(8, dpi)
        } else {
            0
        };
        let room = (b.row.x + b.row.w - inset - x - button_room).max(1);
        self.put_name_and_dim(
            win,
            cx,
            (TEXT_USER_NAME + i, TEXT_USER_DIM + i),
            (&r.name, r.tag().map(|t| t.to_string())),
            (b.row, x, room),
            (ink, dim),
        );
        self.paint_user_button(win, cx, (i, r, b), (lit, dim));
    }

    /// The ignore button (`Ignore`) of an app's row, or the restore button (`Restore`) of an ignored one: only while the
    /// pointer is on the row or it has the focus, and only when the app has an image name to put on the list.
    fn paint_user_button(
        &mut self,
        win: &mut GlassWindow,
        cx: &Cx,
        row: (usize, &UserRow, &UserBox),
        look: (bool, [f32; 4]),
    ) {
        let (i, r, b) = row;
        let (lit, dim) = look;
        let here = matches!(self.hover, Some(Target::User(j) | Target::UserButton(j)) if j == i)
            || self.focus == Some(Target::User(i));
        if !here || !b.has_button {
            win.clear_quad(QUAD_USER_BTN + i);
            return;
        }
        let g = if r.ignored {
            Glyph::Restore
        } else {
            Glyph::Ignore
        };
        let ink = if self.hover == Some(Target::UserButton(i)) {
            if lit {
                cx.pal.plate_text
            } else {
                cx.pal.text
            }
        } else {
            dim
        };
        self.put_glyph(win, cx, QUAD_USER_BTN + i, g, (b.button, ink, 1.0));
    }

    /// The app's icon; an ignored app's is at 40 %. A disc stands in until the icon arrives, or for an app with no icon.
    fn paint_user_icon(
        &mut self,
        win: &mut GlassWindow,
        cx: &Cx,
        row: (usize, &UserRow, &UserBox),
        opacity: f32,
    ) {
        let (i, r, b) = row;
        let quad = QUAD_USER_ICON + i;
        let side = px(style::ICON, self.dpi);
        let ready = r
            .icon
            .as_ref()
            .and_then(|t| self.pics.icon(win, IMAGE_USER + i, t, side.max(1) as u32));
        let c = b.icon.centre();
        let (w, h, image, fill, radius) = match ready {
            Some((w, h)) => (w as f32, h as f32, Some(IMAGE_USER + i), [1.0; 4], 0.0),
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

    /// "Sound settings…" and "Microphone privacy…".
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
        for (slot, text, row, target) in [
            (TEXT_SOUND, SOUND_LABEL, self.layout.sound, Target::Sound),
            (
                TEXT_PRIVACY,
                PRIVACY_LABEL,
                self.layout.privacy,
                Target::Privacy,
            ),
        ] {
            put_text(
                win,
                slot,
                text,
                label.with_max_width(room),
                text_at(cx, row, row.x + inset, h),
                ink(target),
            );
        }
    }
}
