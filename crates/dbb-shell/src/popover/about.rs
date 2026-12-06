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
        let measure = self.measure;
        let (title_style, line_style, label_style, hint_style) = styles(dpi);
        // The text of a row: its left edge `inset` in, centred on the row's height. A line is cut where the row ends.
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let at = |r: IRect, h: i32| {
            [
                origin[0] + r.x as f32 + inset,
                origin[1] + r.y as f32 + (r.h - h) as f32 / 2.0,
            ]
        };
        let room = (self.layout.title.w - 2 * inset as i32).max(1) as u32;
        let (title_style, line_style) = (
            title_style.with_max_width(room),
            line_style.with_max_width(room),
        );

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
            Event::Char(_) | Event::Timer | Event::Wheel { .. } => {}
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
mod tests {
    use super::*;
    use crate::popover::PIN_BTN;
    use std::cell::RefCell;

    thread_local! {
        static OPENED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn record(target: &str) {
        OPENED.with(|o| o.borrow_mut().push(target.to_string()));
    }

    fn opened() -> Vec<String> {
        OPENED.with(|o| std::mem::take(&mut *o.borrow_mut()))
    }

    fn work() -> Rect {
        Rect {
            left: 0,
            top: 37,
            right: 1920,
            bottom: 1080 - 85,
        }
    }

    fn about(credits: Option<&str>) -> About {
        opened();
        let anchor = Anchor::Below(Rect {
            left: 10,
            top: 5,
            right: 60,
            bottom: 32,
        });
        About::with(
            anchor,
            work(),
            96,
            "0.3.1",
            credits.map(PathBuf::from),
            record,
            fixed_measure,
        )
    }

    /// Half an em per character: no GDI (measuring on parallel test threads is not stable).
    fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
        (
            s.chars().count() as i32 * style.px as i32 / 2 + 4,
            style.px as i32 + 5,
        )
    }

    fn centre(a: &About, link: usize) -> (i32, i32) {
        let [x, y] = a.layout.links[link].centre();
        (a.glass.left + x as i32, a.glass.top + y as i32)
    }

    fn click(a: &mut About, link: usize) -> Reply {
        let (x, y) = centre(a, link);
        a.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        a.event(Event::MouseUp {
            x,
            y,
            primary: true,
        })
    }

    #[test]
    fn the_credits_link_prefers_the_installed_file_and_falls_back_to_the_repository() {
        assert_eq!(
            link_target(0, Some(Path::new(r"C:\dbb\CREDITS.md"))),
            r"C:\dbb\CREDITS.md"
        );
        assert_eq!(
            link_target(0, None),
            "https://github.com/NoxLoveYa/desktop-but-better/blob/main/CREDITS.md"
        );
        assert_eq!(
            link_target(1, Some(Path::new(r"C:\dbb\CREDITS.md"))),
            REPO_URL
        );
        assert_eq!(link_target(1, None), REPO_URL);
    }

    #[test]
    fn the_layout_stacks_the_rows_inside_the_padding() {
        let l = Layout::new(
            96,
            Widths {
                title: 100,
                lines: 90,
                link: 120,
            },
        );
        assert_eq!(l.w, MIN_W);
        let rows = [
            l.title,
            l.version,
            l.licence,
            l.separator,
            l.links[0],
            l.links[1],
        ];
        assert_eq!(rows[0].y, 6);
        for pair in rows.windows(2) {
            assert_eq!(pair[0].y + pair[0].h, pair[1].y, "no gap, no overlap");
        }
        assert!(rows.iter().all(|r| r.x == 6 && r.w == l.w - 12));
        assert_eq!(l.h, l.links[1].y + l.links[1].h + 6);
        assert_eq!(l.links[0].h, style::ROW_H);
    }

    #[test]
    fn a_wide_text_widens_the_popover_and_the_scale_grows_it() {
        let wide = Layout::new(
            96,
            Widths {
                title: 100,
                lines: 90,
                link: 300,
            },
        );
        assert_eq!(wide.w, 300 + style::HINT_GAP + 2 * (6 + 10));
        let long_title = Layout::new(
            96,
            Widths {
                title: 400,
                lines: 0,
                link: 0,
            },
        );
        assert_eq!(
            long_title.w,
            400 + pin_room(96) + 2 * (6 + 10),
            "the title leaves room for the pin button"
        );
        let big = Layout::new(
            192,
            Widths {
                title: 100,
                lines: 90,
                link: 120,
            },
        );
        assert_eq!(
            (big.w, big.h),
            (2 * MIN_W, 2 * Layout::new(96, Widths::default()).h)
        );
    }

    #[test]
    fn a_very_wide_text_stops_widening_the_popover_at_the_maximum() {
        let huge = Layout::new(
            96,
            Widths {
                title: 5000,
                lines: 0,
                link: 0,
            },
        );
        assert_eq!(huge.w, MAX_W);
        assert_eq!(
            Layout::new(
                192,
                Widths {
                    title: 5000,
                    lines: 0,
                    link: 0
                }
            )
            .w,
            2 * MAX_W
        );
        assert_eq!(
            Layout::new(
                96,
                Widths {
                    title: 300,
                    lines: 0,
                    link: 0
                }
            )
            .w,
            300 + pin_room(96) + 2 * (6 + 10),
            "below the maximum nothing changes"
        );
    }

    #[test]
    fn the_pin_button_ends_the_title_row_and_covers_no_text_or_link() {
        for (dpi, title) in [(96, 100), (96, 5000), (144, 140), (192, 100)] {
            let l = Layout::new(
                dpi,
                Widths {
                    title,
                    lines: 90,
                    link: 120,
                },
            );
            let pin = l.pin;
            assert_eq!(
                (pin.x + pin.w, pin.w),
                (l.title.x + l.title.w, px(PIN_BTN, dpi)),
                "flush right in the title row"
            );
            assert!(
                pin.y >= l.title.y && pin.y + pin.h <= l.title.y + l.title.h,
                "{pin:?} in {:?}",
                l.title
            );
            // The title text starts `inset` in and is `title` wide (up to what the popover can hold): the button is right of it.
            let inset = px(style::ROW_PAD_X, dpi);
            if l.w < px(MAX_W, dpi) {
                assert!(
                    l.title.x + inset + title <= pin.x,
                    "the title ends before the button"
                );
            }
            let [x, y] = pin.centre();
            assert_eq!(l.link_at(x as i32, y as i32), None);
        }
    }

    #[test]
    fn a_click_on_the_pin_button_pins_and_a_click_on_a_link_still_opens_it() {
        use crate::popup::Content;
        let a = about(None);
        let at = |a: &About, r: IRect| (a.glass.left + r.x + r.w / 2, a.glass.top + r.y + r.h / 2);
        let (pin_at, link_at) = (at(&a, a.layout.pin), at(&a, a.layout.links[0]));
        let mut p = super::super::pin::Pin::new(a, false);
        p.event(Event::MouseDown {
            x: pin_at.0,
            y: pin_at.1,
            primary: true,
        });
        p.event(Event::MouseUp {
            x: pin_at.0,
            y: pin_at.1,
            primary: true,
        });
        assert_eq!(p.take_pin_request(), Some(true));
        assert!(opened().is_empty(), "the pin is no link");
        p.event(Event::MouseDown {
            x: link_at.0,
            y: link_at.1,
            primary: true,
        });
        let r = p.event(Event::MouseUp {
            x: link_at.0,
            y: link_at.1,
            primary: true,
        });
        assert_eq!(opened().len(), 1);
        assert!(!r.close, "pinned: the link opens and the popover stays");
        assert_eq!(p.take_pin_request(), None);
    }

    #[test]
    fn links_are_found_by_position_and_nothing_else_is() {
        let l = Layout::new(96, Widths::default());
        for i in 0..2 {
            let [x, y] = l.links[i].centre();
            assert_eq!(l.link_at(x as i32, y as i32), Some(i));
        }
        let [x, y] = l.licence.centre();
        assert_eq!(l.link_at(x as i32, y as i32), None);
        assert_eq!(l.link_at(0, 0), None);
    }

    #[test]
    fn it_opens_under_its_anchor_with_the_version_line() {
        let mut a = about(None);
        assert_eq!(a.version_line, "Version 0.3.1");
        assert_eq!((a.glass.left, a.glass.top), (10, 32 + style::ANCHOR_GAP));
        assert_eq!(
            (a.glass.width(), a.glass.height()),
            (a.layout.w, a.layout.h)
        );
        assert_eq!(a.max_levels(), 1);
        let plans = a.plan();
        assert_eq!((plans.len(), plans[0].glass), (1, a.glass));
    }

    #[test]
    fn a_click_on_a_link_opens_it_and_closes() {
        let mut a = about(Some(r"C:\dbb\CREDITS.md"));
        let r = click(&mut a, 0);
        assert!(r.close);
        assert_eq!(opened(), [r"C:\dbb\CREDITS.md"]);
        let mut a = about(None);
        assert!(click(&mut a, 1).close);
        assert_eq!(opened(), [REPO_URL]);
    }

    #[test]
    fn a_click_needs_the_press_and_the_release_on_the_same_link_with_the_primary_button() {
        let mut a = about(None);
        let (x0, y0) = centre(&a, 0);
        let (x1, y1) = centre(&a, 1);
        a.event(Event::MouseDown {
            x: x0,
            y: y0,
            primary: true,
        });
        assert!(
            !a.event(Event::MouseUp {
                x: x1,
                y: y1,
                primary: true
            })
            .close
        );
        assert!(
            !a.event(Event::MouseUp {
                x: x0,
                y: y0,
                primary: true
            })
            .close,
            "no press, no click"
        );
        a.event(Event::MouseDown {
            x: x0,
            y: y0,
            primary: false,
        });
        assert!(
            !a.event(Event::MouseUp {
                x: x0,
                y: y0,
                primary: false
            })
            .close
        );
        // A press on the text rows opens nothing.
        let [tx, ty] = a.layout.licence.centre();
        let (tx, ty) = (a.glass.left + tx as i32, a.glass.top + ty as i32);
        a.event(Event::MouseDown {
            x: tx,
            y: ty,
            primary: true,
        });
        assert!(
            !a.event(Event::MouseUp {
                x: tx,
                y: ty,
                primary: true
            })
            .close
        );
        assert!(opened().is_empty());
    }

    #[test]
    fn hover_lights_a_link_and_leaving_clears_it() {
        let mut a = about(None);
        let (x, y) = centre(&a, 1);
        assert!(a.event(Event::MouseMove { x, y }).redraw);
        assert_eq!(a.selected, Some(1));
        assert!(
            !a.event(Event::MouseMove { x, y }).redraw,
            "the same row again"
        );
        assert!(
            a.event(Event::MouseMove {
                x: a.glass.left + 2,
                y: a.glass.top + 2
            })
            .redraw
        );
        assert_eq!(a.selected, None);
    }

    #[test]
    fn a_press_asks_for_the_pressed_plate_and_a_release_elsewhere_clears_it() {
        let mut a = about(None);
        let (x, y) = centre(&a, 0);
        a.event(Event::MouseMove { x, y });
        assert!(
            a.event(Event::MouseDown {
                x,
                y,
                primary: true
            })
            .redraw
        );
        assert_eq!(a.pressed, Some(0));
        let r = a.event(Event::MouseUp {
            x: a.glass.left + 2,
            y: a.glass.top + 2,
            primary: true,
        });
        assert!(r.redraw && !r.close);
        assert_eq!(a.pressed, None);
        assert!(opened().is_empty());
        assert!(
            !a.event(Event::MouseDown {
                x,
                y,
                primary: false
            })
            .redraw,
            "a secondary button draws nothing"
        );
    }

    #[test]
    fn a_press_never_stays_drawn_after_any_button_up_or_a_lost_capture() {
        let mut a = about(None);
        let (x, y) = centre(&a, 0);
        a.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        // The other button's release ends the press too: the plate goes back to the hover one.
        let r = a.event(Event::MouseUp {
            x,
            y,
            primary: false,
        });
        assert!(r.redraw && !r.close);
        assert_eq!(a.pressed, None);
        // The capture is lost while pressed: nothing will release it.
        a.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        assert!(a.event(Event::CaptureLost).redraw);
        assert_eq!(a.pressed, None);
        assert!(
            !a.event(Event::CaptureLost).redraw,
            "nothing pressed, nothing to draw"
        );
    }

    #[test]
    fn the_keyboard_picks_a_link_and_opens_it() {
        let mut a = about(None);
        assert!(
            !a.event(Event::Key(VK_RETURN)).close,
            "nothing is picked yet"
        );
        assert!(a.event(Event::Key(VK_DOWN)).redraw);
        assert_eq!(a.selected, Some(0));
        a.event(Event::Key(VK_TAB));
        assert_eq!(a.selected, Some(1));
        a.event(Event::Key(VK_DOWN));
        assert_eq!(a.selected, Some(0), "wraps");
        a.event(Event::Key(VK_UP));
        assert_eq!(a.selected, Some(1), "wraps back");
        let r = a.event(Event::Key(VK_SPACE));
        assert!(r.close);
        assert_eq!(opened(), [REPO_URL]);
        // Up from nothing starts at the last link.
        let mut a = about(None);
        a.event(Event::Key(VK_UP));
        assert_eq!(a.selected, Some(1));
        assert!(a.event(Event::Key(VK_RETURN)).close);
    }

    #[test]
    fn escape_closes_without_opening_anything() {
        let mut a = about(None);
        assert!(a.event(Event::Key(VK_ESCAPE)).close);
        assert!(opened().is_empty());
        let mut a = about(None);
        for e in [Event::Char('x'), Event::Timer, Event::Key(0x41)] {
            let r = a.event(e);
            assert!(!r.close && !r.redraw, "{e:?}");
        }
    }
}
