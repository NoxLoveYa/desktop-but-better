//! One open menu: its levels, where they are on the screen, and how it answers keys, the pointer and the hover timer.
//! It is the `popup::Content` of a menu; the state machine is `nav`, the boxes are `layout`, the drawing is `paint`.

use dbb_glass::RectF;
use dbb_win::{backdrop::Rect, text};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::PostMessageW,
};

use super::layout::{self, LevelLayout};
use super::model::MenuModel;
use super::nav::{Key, Nav, Out, Timer};
use super::paint::{shared_icons, IconSource, Painter};
use super::style::{self, px, Hc, Palette};
use super::WM_APP_MENU;
use crate::glass_window::{GlassWindow, Look};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};

// Virtual-key codes (`VK_*`).
const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;
const VK_ESCAPE: u32 = 0x1B;
const VK_SPACE: u32 = 0x20;
const VK_END: u32 = 0x23;
const VK_HOME: u32 = 0x24;
const VK_LEFT: u32 = 0x25;
const VK_UP: u32 = 0x26;
const VK_RIGHT: u32 = 0x27;
const VK_DOWN: u32 = 0x28;
const VK_DELETE: u32 = 0x2E;

/// A virtual-key code as a menu key.
pub fn key_of(vk: u32) -> Option<Key> {
    Some(match vk {
        VK_UP => Key::Up,
        VK_DOWN | VK_TAB => Key::Down,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_RETURN => Key::Enter,
        VK_SPACE => Key::Space,
        VK_ESCAPE => Key::Escape,
        VK_DELETE => Key::Delete,
        _ => return None,
    })
}

/// The padded size of `text` as an image, from GDI; a rough guess when GDI refuses.
fn measure(s: &str, style: &text::TextStyle) -> (i32, i32) {
    match text::measure(s, *style) {
        Ok(m) => (m.size[0] as i32, m.size[1] as i32),
        Err(_) => (
            s.chars().count() as i32 * style.px as i32 / 2 + 4,
            style.px as i32 + 5,
        ),
    }
}

pub struct Menu {
    nav: Nav,
    anchor: Anchor,
    /// Work area of the monitor the menu opened on, and its scale.
    work: Rect,
    dpi: u32,
    owner: isize,
    max_levels: usize,
    /// Per open level: what its layout was made for (the row of the level below that opened it, and whether it shows
    /// that row's context rows), the layout and the glass rectangle on the screen.
    keys: Vec<(usize, bool)>,
    layouts: Vec<LevelLayout>,
    places: Vec<Rect>,
    /// A button went down on this `(level, row)`; the pick happens when it comes up on the same row.
    pressed: Option<(usize, usize)>,
    picked: Option<u32>,
    /// The row whose pick opens another popup at once (the dbb menu's About).
    hands_over: Option<u32>,
    /// What sizes the text of a level (the tests give fixed widths: GDI measuring on parallel test threads is not stable).
    measure: fn(&str, &text::TextStyle) -> (i32, i32),
    /// Where the icons of image rows come from.
    icons: IconSource,
    hc: Hc,
    painter: Painter,
}

impl Menu {
    pub fn new(model: MenuModel, anchor: Anchor, work: Rect, dpi: u32, owner: isize) -> Self {
        let max_levels = model.depth();
        Self {
            nav: Nav::new(model),
            anchor,
            work,
            dpi,
            owner,
            max_levels,
            keys: Vec::new(),
            layouts: Vec::new(),
            places: Vec::new(),
            pressed: None,
            picked: None,
            hands_over: None,
            measure,
            icons: shared_icons,
            hc: style::system_hc(),
            painter: Painter::default(),
        }
    }

    /// Picking row `id` opens another popup at once: the foreground is not given back in between (`Content::hands_over`).
    pub fn with_hands_over(mut self, id: Option<u32>) -> Self {
        self.hands_over = id;
        self
    }

    /// Brings `layouts` and `places` up to date with the open levels.
    fn arrange(&mut self) {
        let depth = self.nav.depth();
        self.keys.truncate(depth);
        self.layouts.truncate(depth);
        self.places.truncate(depth);
        for level in 0..depth {
            let key = if level == 0 {
                (usize::MAX, false)
            } else {
                (
                    self.nav.opener(level - 1).unwrap_or(usize::MAX),
                    self.nav.is_context(level),
                )
            };
            if self.keys.get(level) != Some(&key) {
                let l = layout::layout(self.nav.rows(level), self.dpi, &self.measure);
                self.keys.truncate(level);
                self.layouts.truncate(level);
                self.keys.push(key);
                self.layouts.push(l);
            }
            let size = (self.layouts[level].w, self.layouts[level].h);
            let glass = if level == 0 {
                place::place(
                    self.anchor,
                    size,
                    self.work,
                    px(style::ANCHOR_GAP, self.dpi),
                )
            } else {
                let parent = self.places[level - 1];
                let row = self.layouts[level - 1]
                    .row(key.0)
                    .map(|r| r.rect)
                    .unwrap_or_default();
                let row = Rect {
                    left: parent.left + row.x,
                    top: parent.top + row.y,
                    right: parent.left + row.x + row.w,
                    bottom: parent.top + row.y + row.h,
                };
                place::place_submenu(
                    parent,
                    row,
                    size,
                    self.work,
                    px(style::SUBMENU_OVERLAP, self.dpi),
                    px(style::PAD, self.dpi),
                )
            };
            if self.places.len() > level {
                self.places[level] = glass;
            } else {
                self.places.push(glass);
            }
        }
    }

    /// The level and the selectable row under a screen point; the deepest level wins where levels overlap.
    fn hit(&self, x: i32, y: i32) -> Option<(usize, Option<usize>)> {
        (0..self.places.len().min(self.layouts.len()))
            .rev()
            .find_map(|level| {
                let g = self.places[level];
                let inside = x >= g.left && x < g.right && y >= g.top && y < g.bottom;
                inside.then(|| (level, self.layouts[level].row_at(x - g.left, y - g.top)))
            })
    }

    /// A button went down at a screen point: the left one presses a row (a submenu row opens at once, like the pointer
    /// resting on it would); the right one opens the context rows of the row under it.
    fn press(&mut self, x: i32, y: i32, primary: bool) -> Out {
        let Some((level, Some(row))) = self.hit(x, y) else {
            return Out::Idle;
        };
        if !primary {
            let out = self.nav.context(level, row);
            if out != Out::Idle {
                self.pressed = None;
            }
            return out;
        }
        let moved = self.nav.hover(level, Some(row));
        if self
            .nav
            .rows(level)
            .get(row)
            .is_some_and(|r| r.opens().is_some())
        {
            self.pressed = None;
            return match self.nav.click(level, row) {
                Out::Idle => moved,
                out => out,
            };
        }
        self.pressed = Some((level, row));
        // The plate gets its pressed colour.
        match moved {
            Out::Idle => Out::Changed,
            out => out,
        }
    }

    /// A button went up: the left one picks the row it went down on.
    fn release(&mut self, x: i32, y: i32, primary: bool) -> Out {
        let pressed = self.pressed.take();
        match (primary, pressed, self.hit(x, y)) {
            (true, Some((l, r)), Some((hl, Some(hr)))) if l == hl && r == hr => {
                self.nav.click(l, r)
            }
            // Released elsewhere: the pressed plate goes back to the hover one.
            (_, Some(_), _) => Out::Changed,
            _ => Out::Idle,
        }
    }

    /// A button that picks nothing went up: a press in progress goes back to the hover plate.
    fn release_elsewhere(&mut self) -> Out {
        self.pressed.take().map_or(Out::Idle, |_| Out::Changed)
    }

    fn reply(&mut self, out: Out) -> Reply {
        let timer = match self.nav.timer() {
            Timer::Keep => TimerRequest::Keep,
            Timer::Arm => TimerRequest::Arm(style::SUBMENU_DELAY_MS),
            Timer::Cancel => TimerRequest::Cancel,
        };
        match out {
            Out::Idle => Reply {
                redraw: false,
                close: false,
                timer,
            },
            Out::Changed => Reply {
                redraw: true,
                close: false,
                timer,
            },
            Out::Pick(id) => {
                self.picked = Some(id);
                Reply {
                    redraw: false,
                    close: true,
                    timer,
                }
            }
            Out::Close => Reply {
                redraw: false,
                close: true,
                timer,
            },
        }
    }
}

impl Content for Menu {
    fn max_levels(&self) -> usize {
        self.max_levels
    }

    /// The right button opens context rows; the middle one must be told apart from it.
    fn wants_middle(&self) -> bool {
        true
    }

    fn plan(&mut self) -> Vec<Plan> {
        self.arrange();
        let radius = px(style::RADIUS, self.dpi);
        let margin = px(style::MARGIN, self.dpi);
        self.places
            .iter()
            .map(|&glass| Plan {
                glass,
                radius,
                margin,
            })
            .collect()
    }

    fn paint(&mut self, level: usize, window: &mut GlassWindow, glass: RectF, look: &Look) {
        let Some(layout) = self.layouts.get(level) else {
            return;
        };
        let pal: Palette = style::menu_palette(look, &self.hc, crate::accent::highlight());
        let selected = self.nav.selected(level);
        let pressed = self
            .pressed
            .is_some_and(|(l, r)| l == level && Some(r) == selected);
        self.painter.paint(
            window,
            level,
            self.nav.rows(level),
            layout,
            selected,
            pressed,
            glass,
            &pal,
            self.dpi,
            self.icons,
        );
    }

    fn event(&mut self, event: Event) -> Reply {
        let out = match event {
            Event::MouseMove { x, y } => match self.hit(x, y) {
                Some((level, row)) => self.nav.hover(level, row),
                None => self.nav.hover_none(),
            },
            Event::MouseDown { x, y, primary } => self.press(x, y, primary),
            Event::MouseUp { x, y, primary } => self.release(x, y, primary),
            // The middle button does nothing (the menu asks for it only to tell it from the right one).
            Event::MiddleUp { .. } => self.release_elsewhere(),
            Event::Key(vk) => key_of(vk).map_or(Out::Idle, |k| self.nav.key(k)),
            Event::Char(c) if c.is_alphanumeric() => self.nav.char(c),
            // Alt is not asked for.
            Event::Char(_)
            | Event::Wheel { .. }
            | Event::MiddleDown { .. }
            | Event::AltUp
            | Event::Frame { .. }
            | Event::KeyRepeat(_) => Out::Idle,
            Event::Timer => self.nav.fire_pending(),
            // The button-up of a press in progress will not come: the plate goes back to the hover one.
            Event::CaptureLost => self.pressed.take().map_or(Out::Idle, |_| Out::Changed),
        };
        self.reply(out)
    }

    fn hands_over(&self) -> bool {
        self.picked.is_some() && self.picked == self.hands_over
    }

    fn closed(&mut self, reason: CloseReason) {
        let Some(id) = self
            .picked
            .take()
            .filter(|_| reason == CloseReason::Content)
        else {
            return;
        };
        if self.owner == 0 {
            return;
        }
        // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(self.owner as *mut _)),
                WM_APP_MENU,
                WPARAM(id as usize),
                LPARAM(0),
            )
        };
    }
}

#[cfg(test)]
mod tests;
