//! The About popover (docs/shell-design.md 9, W12): the name, the version and the licence, and two links: `CREDITS.md`
//! (the file next to the exe when the install has it, else its page in the repository) and the source. A link is
//! opened by the shell on a worker (`actions::open_target`) and closes the popover. Up/Down/Tab pick a link, Enter or
//! Space opens it, Esc closes.
//!
//! The boxes ([`Layout`]) and the answers to input are pure and unit-tested; the file the link opens is injected.

use std::path::{Path, PathBuf};

use dbb_glass::{Fill, RectF};
use dbb_win::{backdrop::Rect, text::TextStyle};

use super::{
    measure, pin::Pinnable, pin_box, pin_room, plan as plan_of, put_text, IRect, Measurer, VK_DOWN,
    VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB, VK_UP, Z_MARK, Z_PLATE,
};
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};

/// The project's page; also where `CREDITS.md` is read when the install has no copy.
pub const REPO_URL: &str = "https://github.com/NoxLoveYa/desktop-but-better";
const NAME: &str = "desktop-but-better";
const LICENCE: &str = "Licence: GPL-3.0-only";

/// The link rows: label and the hint at the right edge.
const LINKS: [(&str, &str); 2] = [("Credits", "CREDITS.md"), ("Source code", "GitHub")];

// Sizes at 100 % scale, in device pixels [U: taste]; the glass, its radius, its film, the row height and the text
// sizes are the menus'.
const MIN_W: i32 = 250;
/// The popover is never wider than this: a longer line is cut with an ellipsis.
const MAX_W: i32 = 480;
const TITLE_H: i32 = 34;
const LINE_H: i32 = 20;
const TITLE_PX: u32 = style::LABEL_PX + 2;
const LINE_PX: u32 = style::HEADER_PX;

/// What opening link `i` hands to the system: a file or a URL.
pub fn link_target(i: usize, credits_file: Option<&Path>) -> String {
    match i {
        0 => credits_file.map_or_else(
            || format!("{REPO_URL}/blob/main/CREDITS.md"),
            |p| p.to_string_lossy().into_owned(),
        ),
        _ => REPO_URL.to_string(),
    }
}

/// The widths (device pixels) the layout needs from the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Widths {
    pub title: i32,
    /// The wider of the version and licence lines.
    pub lines: i32,
    /// The widest link row: its label, and its hint.
    pub link: i32,
}

/// Where everything is, in glass pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub title: IRect,
    pub version: IRect,
    pub licence: IRect,
    pub separator: IRect,
    pub links: [IRect; LINKS.len()],
    /// The pin button, at the right end of the title row.
    pub pin: IRect,
}

impl Layout {
    pub fn new(dpi: u32, widths: Widths) -> Self {
        let (pad, inset) = (px(style::PAD, dpi), px(style::ROW_PAD_X, dpi));
        let content = (widths.title + pin_room(dpi))
            .max(widths.lines)
            .max(widths.link + px(style::HINT_GAP, dpi));
        let w = px(MIN_W, dpi)
            .max(content + 2 * (pad + inset))
            .min(px(MAX_W, dpi));
        let row = |y: i32, h: i32| IRect {
            x: pad,
            y,
            w: w - 2 * pad,
            h,
        };
        let mut y = pad;
        let mut next = |h: i32| {
            let r = row(y, h);
            y += h;
            r
        };
        let title = next(px(TITLE_H, dpi));
        let version = next(px(LINE_H, dpi));
        let licence = next(px(LINE_H, dpi));
        let separator = next(px(style::SEPARATOR_H, dpi));
        let links = [next(px(style::ROW_H, dpi)), next(px(style::ROW_H, dpi))];
        Self {
            w,
            h: y + pad,
            title,
            version,
            licence,
            separator,
            links,
            pin: pin_box(title, dpi),
        }
    }

    /// The link row at a point of the glass.
    pub fn link_at(&self, x: i32, y: i32) -> Option<usize> {
        self.links.iter().position(|r| r.contains(x, y))
    }
}

// Slots of the window's content model.
const QUAD_PLATE: usize = 0;
const QUAD_LINE: usize = 1;
const TEXT_TITLE: usize = 0;
const TEXT_VERSION: usize = 1;
const TEXT_LICENCE: usize = 2;
const TEXT_LINK: usize = 3;

pub struct About {
    layout: Layout,
    version_line: String,
    credits_file: Option<PathBuf>,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    selected: Option<usize>,
    pressed: Option<usize>,
    /// What a link is opened with.
    open: fn(&str),
    measure: Measurer,
}

impl About {
    /// The popover under `anchor` on the monitor with work area `work`. `credits_file`: the `CREDITS.md` of the install.
    pub fn new(
        anchor: Anchor,
        work: Rect,
        dpi: u32,
        version: &str,
        credits_file: Option<PathBuf>,
    ) -> Self {
        Self::with(
            anchor,
            work,
            dpi,
            version,
            credits_file,
            crate::actions::open_target,
            measure,
        )
    }

    /// `open`: what a link is opened with; `measure`: what sizes the text (the tests give fixed widths).
    fn with(
        anchor: Anchor,
        work: Rect,
        dpi: u32,
        version: &str,
        credits_file: Option<PathBuf>,
        open: fn(&str),
        measure: Measurer,
    ) -> Self {
        let version_line = format!("Version {version}");
        let (title_style, line_style, label_style, hint_style) = styles(dpi);
        let widths = Widths {
            title: measure(NAME, &title_style).0,
            lines: measure(&version_line, &line_style)
                .0
                .max(measure(LICENCE, &line_style).0),
            link: LINKS
                .iter()
                .map(|(label, hint)| measure(label, &label_style).0 + measure(hint, &hint_style).0)
                .max()
                .unwrap_or(0),
        };
        let layout = Layout::new(dpi, widths);
        let glass = place::place(
            anchor,
            (layout.w, layout.h),
            work,
            px(style::ANCHOR_GAP, dpi),
        );
        Self {
            layout,
            version_line,
            credits_file,
            glass,
            dpi,
            hc: style::system_hc(),
            selected: None,
            pressed: None,
            open,
            measure,
        }
    }

    fn link_at(&self, x: i32, y: i32) -> Option<usize> {
        self.layout.link_at(x - self.glass.left, y - self.glass.top)
    }

    /// Opens link `i` and closes the popover.
    fn activate(&mut self, i: usize) -> Reply {
        (self.open)(&link_target(i, self.credits_file.as_deref()));
        Reply {
            redraw: false,
            close: true,
            timer: TimerRequest::Keep,
        }
    }

    /// Moves the selection by `step` (1 or -1) over the links, wrapping; from none it starts at the near end.
    fn select(&mut self, step: i32) {
        let n = LINKS.len() as i32;
        self.selected = Some(match self.selected {
            Some(i) => (i as i32 + step).rem_euclid(n) as usize,
            None if step > 0 => 0,
            None => LINKS.len() - 1,
        });
    }
}

fn styles(dpi: u32) -> (TextStyle, TextStyle, TextStyle, TextStyle) {
    let size = |base: u32| px(base as i32, dpi).max(1) as u32;
    (
        TextStyle::semibold(size(TITLE_PX)),
        TextStyle::regular(size(LINE_PX)),
        TextStyle::regular(size(style::LABEL_PX)),
        TextStyle::regular(size(style::HINT_PX)),
    )
}

/// The text of a row: its left edge `inset` in, centred on the row's height. A line is cut where the row ends.
fn text_at(origin: [f32; 2], inset: f32, r: IRect, h: i32) -> [f32; 2] {
    [
        origin[0] + r.x as f32 + inset,
        origin[1] + r.y as f32 + (r.h - h) as f32 / 2.0,
    ]
}

impl About {
    /// The name, the version and the licence.
    fn paint_head(
        &self,
        win: &mut GlassWindow,
        pal: &style::Palette,
        origin: [f32; 2],
        inset: f32,
        title_style: TextStyle,
        line_style: TextStyle,
    ) {
        let measure = self.measure;
        let at = |r: IRect, h: i32| text_at(origin, inset, r, h);
        put_text(
            win,
            TEXT_TITLE,
            NAME,
            title_style,
            at(self.layout.title, measure(NAME, &title_style).1),
            pal.text,
        );
        put_text(
            win,
            TEXT_VERSION,
            &self.version_line,
            line_style,
            at(self.layout.version, measure("0", &line_style).1),
            pal.dim,
        );
        put_text(
            win,
            TEXT_LICENCE,
            LICENCE,
            line_style,
            at(self.layout.licence, measure("0", &line_style).1),
            pal.dim,
        );
    }

    /// The line between the head and the links.
    fn paint_separator(
        &self,
        win: &mut GlassWindow,
        pal: &style::Palette,
        origin: [f32; 2],
        inset: f32,
    ) {
        let dpi = self.dpi;
        let sep = self.layout.separator;
        let line = IRect {
            x: sep.x + inset as i32,
            y: sep.y + sep.h / 2,
            w: sep.w - 2 * inset as i32,
            h: px(1, dpi).max(1),
        };
        win.set_quad(
            QUAD_LINE,
            QuadSpec {
                z: Z_MARK,
                rect: line.shifted(origin),
                radius: 0.0,
                fill: Fill::Solid(pal.separator),
                image: None,
                opacity: 1.0,
            },
        );
    }

    /// The plate of the selected link, and the label and hint of every link.
    fn paint_links(
        &self,
        win: &mut GlassWindow,
        pal: &style::Palette,
        origin: [f32; 2],
        inset: f32,
        label_style: TextStyle,
        hint_style: TextStyle,
    ) {
        let dpi = self.dpi;
        let measure = self.measure;
        let at = |r: IRect, h: i32| text_at(origin, inset, r, h);
        match self.selected {
            Some(i) => win.set_quad(
                QUAD_PLATE,
                QuadSpec {
                    z: Z_PLATE,
                    rect: self.layout.links[i].shifted(origin),
                    radius: px(style::ROW_RADIUS, dpi) as f32,
                    fill: Fill::Solid(pal.plate_of(self.pressed == Some(i))),
                    image: None,
                    opacity: 1.0,
                },
            ),
            None => win.clear_quad(QUAD_PLATE),
        }
        for (i, (label, hint)) in LINKS.iter().enumerate() {
            let row = self.layout.links[i];
            let lit = self.selected == Some(i);
            let (ink, dim) = if lit {
                (pal.plate_text, pal.plate_text)
            } else {
                (pal.text, pal.dim)
            };
            put_text(
                win,
                TEXT_LINK + 2 * i,
                label,
                label_style,
                at(row, measure("0", &label_style).1),
                ink,
            );
            let (hint_w, hint_h) = measure(hint, &hint_style);
            let hint_at = [
                origin[0] + (row.x + row.w) as f32 - inset - hint_w as f32,
                origin[1] + row.y as f32 + (row.h - hint_h) as f32 / 2.0,
            ];
            put_text(win, TEXT_LINK + 2 * i + 1, hint, hint_style, hint_at, dim);
        }
    }
}

impl Content for About {
    fn max_levels(&self) -> usize {
        1
    }

    fn plan(&mut self) -> Vec<Plan> {
        vec![plan_of(self.glass, self.dpi)]
    }

    fn paint(&mut self, level: usize, win: &mut GlassWindow, glass: RectF, look: &Look) {
        if level != 0 {
            return;
        }
        let dpi = self.dpi;
        let pal = style::palette(look, &self.hc);
        let origin = [glass.x, glass.y];
        win.set_glass(0, glass, px(style::RADIUS, dpi) as f32);
        let (title_style, line_style, label_style, hint_style) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let room = (self.layout.title.w - 2 * inset as i32).max(1) as u32;
        let (title_style, line_style) = (
            title_style.with_max_width(room),
            line_style.with_max_width(room),
        );

        self.paint_head(win, &pal, origin, inset, title_style, line_style);
        self.paint_separator(win, &pal, origin, inset);
        self.paint_links(win, &pal, origin, inset, label_style, hint_style);
    }

    fn event(&mut self, event: Event) -> Reply {
        let mut changed = false;
        match event {
            Event::MouseMove { x, y } => {
                let hit = self.link_at(x, y);
                if hit != self.selected {
                    self.selected = hit;
                    changed = true;
                }
            }
            Event::MouseDown { x, y, primary } => {
                let before = self.pressed;
                self.pressed = self.link_at(x, y).filter(|_| primary);
                // The plate takes its pressed colour (or goes back to the hover one: another button went down).
                changed = self.pressed.is_some() || before.is_some();
            }
            Event::MouseUp { x, y, primary } => {
                if let Some(pressed) = self.pressed.take() {
                    // The pressed plate goes back to the hover one, whatever the button.
                    changed = true;
                    if primary && self.link_at(x, y) == Some(pressed) {
                        return self.activate(pressed);
                    }
                }
            }
            Event::CaptureLost => changed = self.pressed.take().is_some(),
            Event::Key(vk) => match vk {
                VK_ESCAPE => {
                    return Reply {
                        redraw: false,
                        close: true,
                        timer: TimerRequest::Keep,
                    }
                }
                VK_DOWN | VK_TAB => {
                    self.select(1);
                    changed = true;
                }
                VK_UP => {
                    self.select(-1);
                    changed = true;
                }
                VK_RETURN | VK_SPACE => {
                    if let Some(i) = self.selected {
                        return self.activate(i);
                    }
                }
                _ => {}
            },
            // The middle button arrives as a non-primary press and Alt is not asked for: nothing else comes.
            Event::Char(_)
            | Event::Timer
            | Event::Wheel { .. }
            | Event::MiddleDown { .. }
            | Event::MiddleUp { .. }
            | Event::AltUp
            | Event::Frame { .. }
            | Event::KeyRepeat(_) => {}
        }
        Reply {
            redraw: changed,
            close: false,
            timer: TimerRequest::Keep,
        }
    }

    fn closed(&mut self, _: CloseReason) {}
}

impl Pinnable for About {
    fn id(&self) -> &'static str {
        "about"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }
}

#[cfg(test)]
mod tests;
