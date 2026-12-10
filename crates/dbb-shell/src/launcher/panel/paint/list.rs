//! The list area (§8.1): section headers, result rows (the top hit larger) and the hint line.

use std::sync::Arc;

use dbb_glass::{Alpha, RectF};
use dbb_launcher::catalog::Kind;
use dbb_launcher::layout::RectI;
use dbb_launcher::view::{Focus, Hint, Row, Section};
use dbb_win::glyph::Glyph;
use dbb_win::text::TextStyle;

use super::metrics::{
    HEADER_PX, ICON_GAP, ROW_ICON, ROW_PAD, SECOND_PX, TITLE_PX, TOP_ICON, TOP_NAME_PX,
};
use super::{
    white_quad, Cx, IconSource, Painter, Spot, Surface, I_ROW_ICON, MAX_HEADERS, MAX_ROWS,
    Q_ROW_ICON, ROW_TEXTS, T_HEADER, T_HINT, T_ROW, Z_ICON,
};
use crate::apps::icons::IconImage;

/// The words of a section header (`None`: the section has no header).
pub(in crate::launcher::panel) fn section_title(s: Section) -> Option<&'static str> {
    Some(match s {
        Section::Apps => "Apps",
        Section::Windows => "Windows",
        Section::Settings => "Settings",
        Section::Places => "Places",
        Section::Actions => "Actions",
        Section::Files => "Files",
        Section::Pinned => "Pinned",
        Section::Recent => "Recent",
        // The command modes show a note instead of a header (§3.6).
        Section::TopHit | Section::Calc | Section::Run | Section::Processes | Section::Web => {
            return None
        }
    })
}

/// The "Enter" hint at the right of the top hit: U+23CE RETURN SYMBOL. The bundled font (JetBrainsMono Nerd Font Mono)
/// has it; it has no U+21B5 (the arrow this was before), which GDI drew as the empty box of a missing glyph.
pub(in crate::launcher::panel) const ENTER_HINT: &str = "\u{23CE}";

/// The label at the right of the top hit.
pub(in crate::launcher::panel) fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::App => "App",
        Kind::Setting => "Settings",
        Kind::ControlPanel => "Control Panel",
        Kind::Place => "Place",
        Kind::Action => "Action",
        Kind::Recent | Kind::File => "File",
        Kind::Calc => "Calculator",
        Kind::Window => "Window",
        Kind::Command => "Command",
        Kind::Process => "Process",
        Kind::Web => "Web search",
    }
}

/// The glyph of an action row, by its key (`act:lock`, `act:restart-anyway`, ...).
pub(in crate::launcher::panel) fn action_glyph(key: &str) -> Glyph {
    let name = key.strip_prefix("act:").unwrap_or(key);
    if name.starts_with("update-restart") {
        Glyph::UpdateRestart
    } else if name.starts_with("update-shutdown") {
        Glyph::UpdateShutDown
    } else if name.starts_with("lock") {
        Glyph::Lock
    } else if name.starts_with("sleep") {
        Glyph::Sleep
    } else if name.starts_with("signout") {
        Glyph::SignOut
    } else if name.starts_with("restart") {
        Glyph::Restart
    } else if name.starts_with("shutdown") {
        Glyph::Quit
    } else {
        Glyph::Gear
    }
}

/// What a row's icon is: the shell's image, or a glyph of ours.
pub(super) enum Pic {
    Image(Arc<IconImage>),
    Glyph(Glyph),
}

/// The icon of `row` at `px`. An icon that is not ready yet is its glyph for now (the app draws again when it comes).
pub(super) fn pic(row: &Row, icons: &mut dyn IconSource, cx: &Cx, px: u32) -> Pic {
    let from_target = |icons: &mut dyn IconSource| {
        row.icon
            .as_ref()
            .and_then(|t| icons.app(t, px))
            .map(Pic::Image)
    };
    match row.kind {
        Kind::Calc => Pic::Glyph(Glyph::Calculator),
        Kind::Setting => Pic::Glyph(Glyph::Gear),
        Kind::Action => Pic::Glyph(action_glyph(&row.key)),
        Kind::ControlPanel => from_target(icons).unwrap_or(Pic::Glyph(Glyph::ControlPanel)),
        // A window shows its app's icon; a program its image's (the glyph stands in until the icon worker answers).
        Kind::App | Kind::Window | Kind::Process => {
            from_target(icons).unwrap_or(Pic::Glyph(Glyph::Window))
        }
        // The `>` prompt itself, and the magnifier of a search.
        Kind::Command => Pic::Glyph(Glyph::ChevronRight),
        Kind::Web => Pic::Glyph(Glyph::Search),
        Kind::Place => from_target(icons).unwrap_or(Pic::Glyph(Glyph::Folder)),
        Kind::File | Kind::Recent => {
            let path = row.key.strip_prefix("file:").unwrap_or_default();
            if cx.folders.contains(path) {
                return Pic::Glyph(Glyph::Folder);
            }
            let ext = std::path::Path::new(path)
                .extension()
                .and_then(|e| e.to_str());
            ext.and_then(|e| icons.file_type(e, px))
                .map(Pic::Image)
                .unwrap_or(Pic::Glyph(Glyph::File))
        }
    }
}

impl Painter {
    /// The section headers; how many were drawn.
    pub(super) fn headers(&mut self, s: &mut dyn Surface, cx: &Cx) -> usize {
        let style = TextStyle::semibold(cx.px(HEADER_PX as i32).max(1) as u32);
        let mut n = 0;
        for (section, rect) in cx.geo.headers().iter().take(MAX_HEADERS) {
            let Some(title) = section_title(*section) else {
                continue;
            };
            let r = cx.rect(*rect);
            let spot = Spot::left(r.x + cx.px(ROW_PAD) as f32, r.y + r.h / 2.0);
            self.text(s, T_HEADER + n, title, style, spot, cx.pal.dim, cx);
            n += 1;
        }
        n
    }

    /// The rows from `first_row` that the layout shows; how many were drawn.
    pub(super) fn rows(
        &mut self,
        s: &mut dyn Surface,
        icons: &mut dyn IconSource,
        cx: &Cx,
    ) -> usize {
        let first = cx.view.first_row;
        let mut k = 0;
        while k < MAX_ROWS {
            let i = first + k;
            let (Some(row), Some(rect)) = (cx.view.rows.get(i), cx.geo.row_rect(i)) else {
                break;
            };
            let lit = cx.view.focus == Some(Focus::Row(i));
            self.row(s, icons, cx, (k, row, lit), rect);
            k += 1;
        }
        k
    }

    fn row(
        &mut self,
        s: &mut dyn Surface,
        icons: &mut dyn IconSource,
        cx: &Cx,
        (k, row, lit): (usize, &Row, bool),
        rect: RectI,
    ) {
        let top = row.section == Section::TopHit;
        let ink = if lit { cx.pal.plate_text } else { cx.pal.text };
        let dim = if lit { cx.pal.plate_text } else { cx.pal.dim };
        let r = cx.rect(rect);
        let (pad, gap) = (cx.px(ROW_PAD) as f32, cx.px(ICON_GAP) as f32);
        let side = cx.px(if top { TOP_ICON } else { ROW_ICON }) as f32;
        let icon = RectF {
            x: r.x + pad,
            y: r.y + (r.h - side) / 2.0,
            w: side,
            h: side,
        };
        self.row_icon(s, icons, cx, (k, row), icon, ink);
        let base = T_ROW + k * ROW_TEXTS;
        let text_x = icon.x + side + gap;
        let cy = r.y + r.h / 2.0;
        if top {
            let right = self.top_hit_right(s, cx, (base, row), (r.x + r.w - pad, cy), dim);
            let avail = (r.x + r.w - pad - right - text_x - gap).max(1.0) as u32;
            let style =
                TextStyle::semibold(cx.px(TOP_NAME_PX as i32).max(1) as u32).with_max_width(avail);
            self.text(s, base, &row.title, style, Spot::left(text_x, cy), ink, cx);
            self.clear_text(s, base + 1);
            return;
        }
        let avail = (r.x + r.w - pad - text_x).max(1.0) as u32;
        let title = TextStyle::regular(cx.px(TITLE_PX as i32).max(1) as u32).with_max_width(avail);
        let second =
            TextStyle::regular(cx.px(SECOND_PX as i32).max(1) as u32).with_max_width(avail);
        self.clear_text(s, base + 2);
        self.clear_text(s, base + 3);
        if row.detail.is_empty() {
            self.text(s, base, &row.title, title, Spot::left(text_x, cy), ink, cx);
            self.clear_text(s, base + 1);
            return;
        }
        // Two lines, centred as a block.
        let (th, sh) = (title.px as f32 * 1.3, second.px as f32 * 1.3);
        let block_top = cy - (th + sh) / 2.0;
        self.text(
            s,
            base,
            &row.title,
            title,
            Spot::left(text_x, block_top + th / 2.0),
            ink,
            cx,
        );
        let spot = Spot::left(text_x, block_top + th + sh / 2.0);
        self.text(s, base + 1, &row.detail, second, spot, dim, cx);
    }

    /// The kind label (or the armed text) and the Enter hint of the top hit, at the right edge. The width they take.
    fn top_hit_right(
        &mut self,
        s: &mut dyn Surface,
        cx: &Cx,
        (base, row): (usize, &Row),
        (edge, cy): (f32, f32),
        dim: [f32; 4],
    ) -> f32 {
        let small = TextStyle::regular(cx.px(SECOND_PX as i32).max(1) as u32);
        let gap = cx.px(ICON_GAP) as f32;
        let enter = self
            .text(
                s,
                base + 3,
                ENTER_HINT,
                small,
                Spot::right(edge, cy),
                dim,
                cx,
            )
            .map_or(0.0, |[w, _]| w as f32 + gap);
        let label = if row.detail.is_empty() {
            kind_name(row.kind)
        } else {
            row.detail.as_str()
        };
        let max = (edge - enter - gap).max(1.0) as u32 / 2;
        let w = self
            .text(
                s,
                base + 2,
                label,
                small.with_max_width(max),
                Spot::right(edge - enter, cy),
                dim,
                cx,
            )
            .map_or(0.0, |[w, _]| w as f32 + gap);
        enter + w
    }

    fn row_icon(
        &mut self,
        s: &mut dyn Surface,
        icons: &mut dyn IconSource,
        cx: &Cx,
        (k, row): (usize, &Row),
        at: RectF,
        ink: [f32; 4],
    ) {
        match pic(row, icons, cx, at.w.round().max(1.0) as u32) {
            Pic::Image(img) => {
                s.image(
                    I_ROW_ICON + k,
                    &img.rgba,
                    [img.w, img.h],
                    Alpha::Premultiplied,
                );
                let (w, h) = (img.w as f32, img.h as f32);
                let rect = RectF {
                    x: at.x + (at.w - w) / 2.0,
                    y: at.y + (at.h - h) / 2.0,
                    w,
                    h,
                };
                s.quad(
                    Q_ROW_ICON + k,
                    white_quad(rect, I_ROW_ICON + k, Z_ICON, cx.fade),
                );
            }
            Pic::Glyph(g) => {
                s.clear_image(I_ROW_ICON + k);
                self.glyph(s, (Q_ROW_ICON + k, g), at, ink, cx);
            }
        }
    }

    /// The hint line of the empty states (§8.5).
    pub(super) fn hint(&mut self, s: &mut dyn Surface, cx: &Cx) {
        let (Some(hint), Some(rect)) = (cx.view.hint, cx.geo.hint_rect()) else {
            self.clear_text(s, T_HINT);
            return;
        };
        let text = match hint {
            Hint::NoPins => "Right-click an app to pin it".to_owned(),
            Hint::LoadingApps => "Loading apps\u{2026}".to_owned(),
            Hint::NoResults => format!("No results for \"{}\"", cx.view.query),
        };
        let r = cx.rect(rect);
        let avail = (r.w - 2.0 * cx.px(ROW_PAD) as f32).max(1.0) as u32;
        let style = TextStyle::regular(cx.px(TITLE_PX as i32).max(1) as u32).with_max_width(avail);
        let spot = Spot::left(r.x + cx.px(ROW_PAD) as f32, r.y + r.h / 2.0);
        self.text(s, T_HINT, &text, style, spot, cx.pal.dim, cx);
    }
}
