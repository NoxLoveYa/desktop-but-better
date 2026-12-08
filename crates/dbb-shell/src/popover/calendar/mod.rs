//! The calendar popover (docs/visual-design.md 2 and 4, W12): a month grid under the clock. Weeks start on the locale's
//! first weekday (`LOCALE_IFIRSTDAYOFWEEK`), the names and the title come from the locale, today sits in the accent,
//! the days of the neighbouring months are dimmed. Previous/next month by the buttons or the arrow and Page keys, "today"
//! by a click on the title or Home or T, Esc closes.
//!
//! Three layers: the date maths ([`month_grid`], [`State`]) and the boxes ([`Layout`]) are pure and unit-tested; the
//! locale readers (`locale`) call Windows; [`Calendar`] is the `popup::Content`. The grid always has six rows, so the
//! popover never changes size when a month is shown. One timer is armed, for midnight; nothing else runs while it is
//! open.

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::{
    backdrop::Rect,
    glyph::{self, Glyph},
    text::TextStyle,
};

use super::{
    accent, measure, pin::Pinnable, plan as plan_of, put_text, put_text_centred, IRect, Measurer,
    VK_DOWN, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_UP, Z_ICON, Z_MARK,
    Z_PLATE,
};
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};

// Sizes at 100 % scale, in device pixels [U: taste]; the glass, its radius and its film are the menus'.
/// Space between the glass edge and the content, above and below.
const PAD: i32 = 12;
/// Space between the glass edge and the content, left and right: more than above and below, so the grid breathes.
const PAD_X: i32 = 22;
/// The header row (title and the two buttons), and the square buttons in it.
const HEADER_H: i32 = 32;
const BUTTON: i32 = 28;
const BUTTON_GAP: i32 = 2;
/// Space between the title and the buttons.
const TITLE_GAP: i32 = 8;
/// Space between the header and the weekday names.
const HEADER_GAP: i32 = 4;
const WEEKDAY_H: i32 = 22;
const DAY_H: i32 = 30;
/// A day column is at least this wide, and wider than its widest text by this much.
const COL_MIN: i32 = 34;
const COL_PAD: i32 = 14;
/// ...and at most this many times `COL_MIN` wide: a very long weekday name is cut instead of widening the popover.
const COL_MAX_FACTOR: i32 = 3;
/// The chevron glyphs.
const ICON: i32 = 16;
/// The today disc is this much smaller than its cell.
const TODAY_INSET: i32 = 3;
/// The hover plate of a day is this much smaller than its cell.
const DAY_PLATE_INSET: i32 = 2;
const DAY_PX: u32 = style::LABEL_PX;
const WEEKDAY_PX: u32 = style::HEADER_PX;
const TITLE_PX: u32 = style::LABEL_PX + 1;

pub const ROWS: usize = 6;
pub const COLS: usize = 7;
/// The years `GetDateFormatEx` accepts, and the ones the calendar shows.
const MIN_YEAR: i32 = 1601;
const MAX_YEAR: i32 = 9999;

mod date;
mod layout;
mod locale;

pub use date::{ms_until_midnight, Date, Month, State};
pub use layout::{Layout, Target};

// --- the content --------------------------------------------------------------------------------------------------------

/// The date as the calendar reads it: today and how long until it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now {
    pub today: Date,
    pub ms_to_midnight: u32,
}

/// The local date now.
fn system_now() -> Now {
    let t = crate::clock::local_time();
    Now {
        today: Date {
            year: i32::from(t.wYear),
            month: u32::from(t.wMonth),
            day: u32::from(t.wDay),
        },
        ms_to_midnight: ms_until_midnight(t.wHour, t.wMinute, t.wSecond, t.wMilliseconds),
    }
}

// Slots of the window's content model: quads, images and text labels each have their own numbers.
const QUAD_HOVER: usize = 0;
const QUAD_TODAY: usize = 1;
const QUAD_PREV: usize = 2;
const QUAD_NEXT: usize = 3;
const IMAGE_PREV: usize = 0;
const IMAGE_NEXT: usize = 1;
const TEXT_TITLE: usize = 0;
const TEXT_WEEKDAY: usize = 1;
const TEXT_DAY: usize = TEXT_WEEKDAY + COLS;

pub struct Calendar {
    state: State,
    layout: Layout,
    /// Short weekday names in the order of the columns.
    names: Vec<String>,
    locale: Option<String>,
    now: fn() -> Now,
    measure: Measurer,
    /// What `measure` answered for the labels painted so far: a month has the same day numbers every paint.
    sizes: Vec<(String, TextStyle, (i32, i32))>,
    /// The title of the month shown, made again only when the month changes.
    title: Option<(Month, String)>,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    hover: Option<Target>,
    pressed: Option<Target>,
    glyphs_set: bool,
}

impl Calendar {
    /// The calendar for the user's locale and the date now, under `anchor` on the monitor with work area `work`.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        Self::with(anchor, work, dpi, None, system_now, measure)
    }

    /// `measure`: what sizes the labels (the tests give fixed widths).
    fn with(
        anchor: Anchor,
        work: Rect,
        dpi: u32,
        locale: Option<&str>,
        now: fn() -> Now,
        measure: Measurer,
    ) -> Self {
        let first = locale::first_weekday(locale);
        let names: Vec<String> = (0..COLS as u32)
            .map(|i| locale::weekday_name(locale, (first + i) % 7))
            .collect();
        let day_style = TextStyle::semibold(px(DAY_PX as i32, dpi).max(1) as u32);
        let weekday_style = TextStyle::regular(px(WEEKDAY_PX as i32, dpi).max(1) as u32);
        let text_w = names
            .iter()
            .map(|n| measure(n, &weekday_style).0)
            .chain([measure("00", &day_style).0])
            .max()
            .unwrap_or(0);
        let layout = Layout::new(dpi, text_w);
        let glass = place::place(
            anchor,
            (layout.w, layout.h),
            work,
            px(style::ANCHOR_GAP, dpi),
        );
        Self {
            state: State::new(now().today, first),
            layout,
            names,
            locale: locale.map(str::to_string),
            now,
            measure,
            sizes: Vec::new(),
            title: None,
            glass,
            dpi,
            hc: style::system_hc(),
            hover: None,
            pressed: None,
            glyphs_set: false,
        }
    }

    /// The button or title at a screen point; the title only counts while it has somewhere to go.
    fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        let t = self
            .layout
            .target_at(x - self.glass.left, y - self.glass.top)?;
        self.usable(t).then_some(t)
    }

    fn usable(&self, t: Target) -> bool {
        t != Target::Title || self.state.can_go_today()
    }

    /// Reads the date; `true` when it changed what is shown.
    fn refresh_today(&mut self) -> bool {
        self.state.set_today((self.now)().today)
    }

    fn activate(&mut self, t: Target) -> bool {
        match t {
            Target::Prev => self.state.step(-1),
            Target::Next => self.state.step(1),
            Target::Title => self.state.go_today(),
            // A day only lights up.
            Target::Day(..) => false,
        }
    }

    /// The size of a label, measured once per text and style.
    fn size_of(&mut self, s: &str, style: &TextStyle) -> (i32, i32) {
        if let Some((_, _, size)) = self.sizes.iter().find(|(t, st, _)| t == s && st == style) {
            return *size;
        }
        let size = (self.measure)(s, style);
        self.sizes.push((s.to_string(), *style, size));
        size
    }

    fn title_text(&mut self) -> &str {
        let m = self.state.shown;
        if self.title.as_ref().is_none_or(|(shown, _)| *shown != m) {
            self.title = Some((
                m,
                locale::month_title(self.locale.as_deref(), m.year, m.month),
            ));
        }
        self.title.as_ref().map_or("", |(_, t)| t.as_str())
    }

    /// Uploads the two chevrons (once per window).
    fn set_glyphs(&mut self, win: &mut GlassWindow) {
        if self.glyphs_set {
            return;
        }
        let size = px(ICON, self.dpi).max(1) as u32;
        let mut ok = true;
        for (slot, g) in [
            (IMAGE_PREV, Glyph::ChevronLeft),
            (IMAGE_NEXT, Glyph::ChevronRight),
        ] {
            match glyph::rasterize(g, size) {
                Some(img) => {
                    if let Err(e) = win.set_image(slot, &img.rgba, size, size, Alpha::Straight) {
                        log::warn!("calendar: glyph {g:?}: {e}");
                        ok = false;
                    }
                }
                None => ok = false,
            }
        }
        self.glyphs_set = ok;
    }

    /// The plate under the hovered button, title or day.
    fn paint_hover(&mut self, win: &mut GlassWindow, origin: [f32; 2], pal: &style::Palette) {
        let dpi = self.dpi;
        // The plate under the hovered button, title or day (stronger while the button is down on it).
        match self.hover.filter(|t| self.usable(*t)) {
            Some(t) => win.set_quad(
                QUAD_HOVER,
                QuadSpec {
                    z: Z_PLATE,
                    rect: self.layout.rect(t).shifted(origin),
                    radius: px(style::ROW_RADIUS, dpi) as f32,
                    fill: Fill::Solid(pal.plate_of(self.pressed == Some(t))),
                    image: None,
                    opacity: 1.0,
                },
            ),
            None => win.clear_quad(QUAD_HOVER),
        }
    }

    /// The title and the two month buttons.
    fn paint_header(&mut self, win: &mut GlassWindow, origin: [f32; 2], pal: &style::Palette) {
        let dpi = self.dpi;
        // The title and the buttons.
        let title_style = TextStyle::semibold(px(TITLE_PX as i32, dpi).max(1) as u32);
        let title = self.layout.rect(Target::Title);
        let title_h = self.size_of("0", &title_style).1;
        let title_origin = [
            origin[0] + title.x as f32 + px(6, dpi) as f32,
            origin[1] + title.y as f32 + (title.h - title_h) as f32 / 2.0,
        ];
        let text = self.title_text().to_string();
        put_text(
            win,
            TEXT_TITLE,
            &text,
            title_style.with_max_width(title.w.max(1) as u32),
            title_origin,
            pal.text,
        );
        let icon = px(ICON, dpi) as f32;
        for (quad, image, t) in [
            (QUAD_PREV, IMAGE_PREV, Target::Prev),
            (QUAD_NEXT, IMAGE_NEXT, Target::Next),
        ] {
            let c = self.layout.rect(t).centre();
            let rect = RectF {
                x: origin[0] + c[0] - icon / 2.0,
                y: origin[1] + c[1] - icon / 2.0,
                w: icon,
                h: icon,
            };
            win.set_quad(
                quad,
                QuadSpec {
                    z: Z_ICON,
                    rect,
                    radius: 0.0,
                    fill: Fill::Solid(pal.text),
                    image: Some(image),
                    opacity: 1.0,
                },
            );
        }
    }

    /// The weekday names.
    fn paint_weekdays(&mut self, win: &mut GlassWindow, origin: [f32; 2], pal: &style::Palette) {
        let dpi = self.dpi;
        // The weekday names.
        let weekday_style = TextStyle::regular(px(WEEKDAY_PX as i32, dpi).max(1) as u32)
            .with_max_width(self.layout.col_w.max(1) as u32);
        for col in 0..self.names.len() {
            let name = self.names[col].clone();
            let size = self.size_of(&name, &weekday_style);
            let c = self.layout.weekday(col).centre();
            put_text_centred(
                win,
                TEXT_WEEKDAY + col,
                &name,
                weekday_style,
                size,
                [origin[0] + c[0], origin[1] + c[1]],
                pal.dim,
            );
        }
    }

    /// The days of the grid and the disc under today.
    fn paint_days(
        &mut self,
        win: &mut GlassWindow,
        origin: [f32; 2],
        pal: &style::Palette,
        accent: [f32; 4],
        on_accent: [f32; 4],
    ) {
        let dpi = self.dpi;
        // The days: today in the accent wherever it shows (also as a neighbour's day), the other months' days dimmed.
        let day_style = TextStyle::regular(px(DAY_PX as i32, dpi).max(1) as u32);
        let today_style = TextStyle::semibold(day_style.px);
        let mut today_cell = None;
        for (row, week) in self.state.grid().iter().enumerate() {
            for (col, cell) in week.iter().enumerate() {
                let rect = self.layout.cell(row, col);
                let is_today = cell.date == self.state.today;
                if is_today {
                    today_cell = Some(rect);
                }
                let (font, ink) = match (is_today, cell.in_month) {
                    (true, _) => (today_style, on_accent),
                    (false, true) => (day_style, pal.text),
                    (false, false) => (day_style, pal.disabled),
                };
                let c = rect.centre();
                let label = cell.date.day.to_string();
                let size = self.size_of(&label, &font);
                put_text_centred(
                    win,
                    TEXT_DAY + row * COLS + col,
                    &label,
                    font,
                    size,
                    [origin[0] + c[0], origin[1] + c[1]],
                    ink,
                );
            }
        }
        match today_cell {
            Some(rect) => {
                let side = (rect.w.min(rect.h) - 2 * px(TODAY_INSET, dpi)).max(1);
                let c = rect.centre();
                let disc = RectF {
                    x: origin[0] + c[0] - side as f32 / 2.0,
                    y: origin[1] + c[1] - side as f32 / 2.0,
                    w: side as f32,
                    h: side as f32,
                };
                win.set_quad(
                    QUAD_TODAY,
                    QuadSpec {
                        z: Z_MARK,
                        rect: disc,
                        radius: side as f32 / 2.0,
                        fill: Fill::Solid(accent),
                        image: None,
                        opacity: 1.0,
                    },
                );
            }
            None => win.clear_quad(QUAD_TODAY),
        }
    }
}

impl Content for Calendar {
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
        let (accent, on_accent) = accent(look, &self.hc);
        let origin = [glass.x, glass.y];
        win.set_glass(0, glass, px(style::RADIUS, dpi) as f32);
        self.set_glyphs(win);

        self.paint_hover(win, origin, &pal);
        self.paint_header(win, origin, &pal);
        self.paint_weekdays(win, origin, &pal);
        self.paint_days(win, origin, &pal, accent, on_accent);
    }

    fn event(&mut self, event: Event) -> Reply {
        // The clock is read on every event but a pointer move: it costs a call, and a calendar left open past midnight
        // still shows the right day when the user touches it, even if the timer was late (the machine slept).
        let mut changed = !matches!(event, Event::MouseMove { .. }) && self.refresh_today();
        let mut close = false;
        match event {
            Event::MouseMove { x, y } => {
                let t = self.target_at(x, y);
                if t != self.hover {
                    self.hover = t;
                    changed = true;
                }
            }
            Event::MouseDown { x, y, primary } => {
                let before = self.pressed;
                // A day does nothing on a click: it keeps its hover plate, with no pressed colour.
                self.pressed = self
                    .target_at(x, y)
                    .filter(|t| primary && !matches!(t, Target::Day(..)));
                // The plate takes its pressed colour (or goes back to the hover one: another button went down).
                changed |= self.pressed.is_some() || before.is_some();
            }
            Event::MouseUp { x, y, primary } => {
                if let Some(pressed) = self.pressed.take() {
                    // The pressed plate goes back to the hover one, whatever the button.
                    changed = true;
                    if primary && self.target_at(x, y) == Some(pressed) {
                        changed |= self.activate(pressed);
                    }
                }
            }
            Event::CaptureLost => changed |= self.pressed.take().is_some(),
            Event::Key(vk) => match vk {
                VK_ESCAPE => close = true,
                VK_LEFT | VK_UP | VK_PRIOR => changed |= self.state.step(-1),
                VK_RIGHT | VK_DOWN | VK_NEXT => changed |= self.state.step(1),
                VK_HOME => changed |= self.state.go_today(),
                _ => {}
            },
            Event::Char('t' | 'T') => changed |= self.state.go_today(),
            // The middle button arrives as a non-primary press and Alt is not asked for: nothing else comes.
            Event::Char(_)
            | Event::Wheel { .. }
            | Event::MiddleDown { .. }
            | Event::MiddleUp { .. }
            | Event::AltUp
            | Event::Frame { .. }
            | Event::KeyRepeat(_) => {}
            // The timer is one-shot: it is armed again for the next midnight.
            Event::Timer => {}
        }
        let timer = if event == Event::Timer {
            TimerRequest::Arm((self.now)().ms_to_midnight)
        } else {
            TimerRequest::Keep
        };
        Reply {
            redraw: changed,
            close,
            timer,
        }
    }

    fn opened(&mut self) -> TimerRequest {
        TimerRequest::Arm((self.now)().ms_to_midnight)
    }

    /// The system time or time zone changed: today may be another day, and midnight is somewhere else.
    fn time_changed(&mut self) -> Reply {
        let redraw = self.refresh_today();
        Reply {
            redraw,
            close: false,
            timer: TimerRequest::Arm((self.now)().ms_to_midnight),
        }
    }

    fn closed(&mut self, _: CloseReason) {}
}

impl Pinnable for Calendar {
    fn id(&self) -> &'static str {
        "calendar"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }
}

#[cfg(test)]
mod tests;
