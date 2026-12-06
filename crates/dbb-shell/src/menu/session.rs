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
use super::paint::Painter;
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
    /// Per open level: what its layout was made for (the row of the level below that opened it), the layout and the
    /// glass rectangle on the screen.
    keys: Vec<usize>,
    layouts: Vec<LevelLayout>,
    places: Vec<Rect>,
    /// A button went down on this `(level, row)`; the pick happens when it comes up on the same row.
    pressed: Option<(usize, usize)>,
    picked: Option<u32>,
    /// The row whose pick opens another popup at once (the dbb menu's About).
    hands_over: Option<u32>,
    /// What sizes the text of a level (the tests give fixed widths: GDI measuring on parallel test threads is not stable).
    measure: fn(&str, &text::TextStyle) -> (i32, i32),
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
                usize::MAX
            } else {
                self.nav.opener(level - 1).unwrap_or(usize::MAX)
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
                    .row(key)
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
        let pal: Palette = style::palette(look, &self.hc);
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
        );
    }

    fn event(&mut self, event: Event) -> Reply {
        let out = match event {
            Event::MouseMove { x, y } => match self.hit(x, y) {
                Some((level, row)) => self.nav.hover(level, row),
                None => self.nav.hover_none(),
            },
            Event::MouseDown { x, y, primary } => match self.hit(x, y) {
                Some((level, Some(row))) if primary => {
                    let moved = self.nav.hover(level, Some(row));
                    if self
                        .nav
                        .rows(level)
                        .get(row)
                        .is_some_and(|r| r.opens().is_some())
                    {
                        // A submenu opens on the press, like the pointer resting on it would.
                        self.pressed = None;
                        match self.nav.click(level, row) {
                            Out::Idle => moved,
                            out => out,
                        }
                    } else {
                        self.pressed = Some((level, row));
                        // The plate gets its pressed colour.
                        match moved {
                            Out::Idle => Out::Changed,
                            out => out,
                        }
                    }
                }
                _ => Out::Idle,
            },
            Event::MouseUp { x, y, primary } => {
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
            Event::Key(vk) => key_of(vk).map_or(Out::Idle, |k| self.nav.key(k)),
            Event::Char(c) if c.is_alphanumeric() => self.nav.char(c),
            Event::Char(_) | Event::Wheel { .. } => Out::Idle,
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
mod tests {
    use super::*;
    use crate::menu::model::Row;

    fn work() -> Rect {
        Rect {
            left: 0,
            top: 37,
            right: 1920,
            bottom: 1080 - 85,
        }
    }

    /// Half an em per character: no GDI.
    fn fixed_measure(s: &str, style: &text::TextStyle) -> (i32, i32) {
        (
            s.chars().count() as i32 * style.px as i32 / 2 + 4,
            style.px as i32 + 5,
        )
    }

    fn menu() -> Menu {
        let model = MenuModel::new(vec![
            Row::header("Finder"),
            Row::item(1, "New window").with_shortcut("Ctrl+N"),
            Row::item(2, "Minimise"),
            Row::Separator,
            Row::submenu("More", vec![Row::item(10, "Alpha"), Row::item(11, "Beta")]),
            Row::item(3, "Quit app"),
        ])
        .with_access_keys();
        let mut m = Menu::new(
            model,
            Anchor::Below(Rect {
                left: 100,
                top: 5,
                right: 180,
                bottom: 32,
            }),
            work(),
            96,
            0,
        );
        m.measure = fixed_measure;
        m.plan();
        m
    }

    /// The centre of row `row` of level `level` on the screen.
    fn centre(m: &Menu, level: usize, row: usize) -> (i32, i32) {
        let r = m.layouts[level].row(row).unwrap().rect;
        let g = m.places[level];
        (g.left + r.x + r.w / 2, g.top + r.y + r.h / 2)
    }

    #[test]
    fn only_the_pick_of_the_handing_over_row_keeps_the_foreground_for_the_next_popup() {
        let handing = || menu().with_hands_over(Some(2));
        let mut m = handing();
        assert!(!m.hands_over(), "nothing is picked yet");
        m.picked = Some(1);
        assert!(!m.hands_over(), "another row");
        m.picked = Some(2);
        assert!(m.hands_over());
        let mut plain = menu();
        plain.picked = Some(2);
        assert!(
            !plain.hands_over(),
            "no row hands over unless the menu was opened that way"
        );
    }

    #[test]
    fn keys_map_to_menu_keys() {
        assert_eq!(key_of(0x26), Some(Key::Up));
        assert_eq!(key_of(0x28), Some(Key::Down));
        assert_eq!(key_of(0x09), Some(Key::Down), "Tab");
        assert_eq!(key_of(0x0D), Some(Key::Enter));
        assert_eq!(key_of(0x1B), Some(Key::Escape));
        assert_eq!(key_of(0x41), None, "letters arrive as characters");
    }

    #[test]
    fn the_first_level_opens_below_its_anchor() {
        let m = menu();
        let g = m.places[0];
        assert_eq!((g.left, g.top), (100, 32 + style::ANCHOR_GAP));
        assert_eq!((g.width(), g.height()), (m.layouts[0].w, m.layouts[0].h));
        assert_eq!(m.max_levels(), 2);
    }

    #[test]
    fn the_plan_has_one_glass_per_open_level() {
        let mut m = menu();
        let plans = m.plan();
        assert_eq!(plans.len(), 1);
        assert_eq!(
            (plans[0].radius, plans[0].margin),
            (style::RADIUS, style::MARGIN)
        );
        let r = m.event(Event::Key(0x28)); // Down
        assert!(r.redraw && !r.close);
        m.event(Event::Key(0x23)); // End
        m.event(Event::Key(0x26)); // Up: "More"
        assert!(m.event(Event::Key(0x27)).redraw, "Right opens the submenu");
        let plans = m.plan();
        assert_eq!(plans.len(), 2);
        let (a, b) = (plans[0].glass, plans[1].glass);
        assert_eq!(
            b.left,
            a.right - style::SUBMENU_OVERLAP,
            "to the right of the first level"
        );
        assert!(b.top >= a.top, "lined up with its row, not above the menu");
    }

    #[test]
    fn hovering_selects_and_leaving_clears() {
        let mut m = menu();
        let (x, y) = centre(&m, 0, 2);
        assert!(m.event(Event::MouseMove { x, y }).redraw);
        assert_eq!(m.nav.selected(0), Some(2));
        assert!(
            !m.event(Event::MouseMove { x, y }).redraw,
            "the same row again"
        );
        assert!(m.event(Event::MouseMove { x: 5, y: 5 }).redraw);
        assert_eq!(m.nav.selected(0), None);
    }

    #[test]
    fn a_click_picks_on_release_over_the_row_it_started_on() {
        let mut m = menu();
        let (x, y) = centre(&m, 0, 1);
        assert!(
            !m.event(Event::MouseDown {
                x,
                y,
                primary: true
            })
            .close,
            "nothing happens on the press"
        );
        let r = m.event(Event::MouseUp {
            x,
            y,
            primary: true,
        });
        assert!(r.close);
        assert_eq!(m.picked, Some(1));
    }

    #[test]
    fn a_press_asks_for_the_pressed_plate_and_a_release_elsewhere_for_the_hover_one() {
        let mut m = menu();
        let (x, y) = centre(&m, 0, 1);
        m.event(Event::MouseMove { x, y });
        assert!(
            m.event(Event::MouseDown {
                x,
                y,
                primary: true
            })
            .redraw,
            "the hover did not change, the plate colour does"
        );
        assert!(m.pressed.is_some());
        let (x2, y2) = centre(&m, 0, 2);
        let r = m.event(Event::MouseUp {
            x: x2,
            y: y2,
            primary: true,
        });
        assert!(r.redraw && !r.close);
        assert!(m.pressed.is_none());
    }

    #[test]
    fn a_lost_capture_lets_a_press_go() {
        let mut m = menu();
        let (x, y) = centre(&m, 0, 1);
        m.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        assert!(m.pressed.is_some());
        let r = m.event(Event::CaptureLost);
        assert!(r.redraw && !r.close);
        assert!(m.pressed.is_none() && m.picked.is_none());
        assert!(
            !m.event(Event::CaptureLost).redraw,
            "nothing pressed, nothing to draw"
        );
    }

    #[test]
    fn releasing_on_another_row_or_without_a_press_picks_nothing() {
        let mut m = menu();
        let (x1, y1) = centre(&m, 0, 1);
        let (x2, y2) = centre(&m, 0, 2);
        m.event(Event::MouseDown {
            x: x1,
            y: y1,
            primary: true,
        });
        assert!(
            !m.event(Event::MouseUp {
                x: x2,
                y: y2,
                primary: true
            })
            .close
        );
        assert!(
            !m.event(Event::MouseUp {
                x: x1,
                y: y1,
                primary: true
            })
            .close,
            "no press, no pick"
        );
        m.event(Event::MouseDown {
            x: x1,
            y: y1,
            primary: false,
        });
        assert!(
            !m.event(Event::MouseUp {
                x: x1,
                y: y1,
                primary: false
            })
            .close,
            "only the primary button picks"
        );
        assert_eq!(m.picked, None);
    }

    #[test]
    fn a_press_on_a_submenu_row_opens_it_at_once() {
        let mut m = menu();
        let (x, y) = centre(&m, 0, 4);
        let r = m.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        assert!(r.redraw && !r.close);
        assert_eq!(m.nav.depth(), 2);
        // The release that follows does not pick or close anything.
        assert!(
            !m.event(Event::MouseUp {
                x,
                y,
                primary: true
            })
            .close
        );
    }

    #[test]
    fn resting_on_a_submenu_row_arms_the_timer_and_the_timer_opens_it() {
        let mut m = menu();
        let (x, y) = centre(&m, 0, 4);
        let r = m.event(Event::MouseMove { x, y });
        assert_eq!(r.timer, TimerRequest::Arm(style::SUBMENU_DELAY_MS));
        assert_eq!(m.nav.depth(), 1);
        let r = m.event(Event::Timer);
        assert!(r.redraw);
        assert_eq!(m.nav.depth(), 2);
        // Now the submenu's row can be hovered and clicked.
        m.plan();
        let (x, y) = centre(&m, 1, 1);
        m.event(Event::MouseMove { x, y });
        assert_eq!(m.nav.selected(1), Some(1));
        m.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        assert!(
            m.event(Event::MouseUp {
                x,
                y,
                primary: true
            })
            .close
        );
        assert_eq!(m.picked, Some(11));
    }

    #[test]
    fn hits_go_to_the_deepest_level_where_levels_overlap() {
        let mut m = menu();
        m.event(Event::Key(0x23));
        m.event(Event::Key(0x26));
        m.event(Event::Key(0x27));
        m.plan();
        let overlap_x = m.places[1].left + 1;
        let y = m.places[1].top + style::PAD + 5;
        let (level, _) = m.hit(overlap_x, y).expect("inside");
        assert_eq!(level, 1);
        assert!(m
            .hit(m.places[0].left + 3, m.places[0].top + 3)
            .is_some_and(|(l, _)| l == 0));
        assert_eq!(m.hit(0, 0), None);
    }

    #[test]
    fn keys_and_access_keys_work_and_escape_closes() {
        let mut m = menu();
        assert!(m.event(Event::Char('q')).close, "Quit app's access key");
        assert_eq!(m.picked, Some(3));
        let mut m = menu();
        assert!(!m.event(Event::Char('?')).close);
        assert!(!m.event(Event::Char('z')).redraw, "no such key");
        assert!(m.event(Event::Key(0x1B)).close);
        assert_eq!(m.picked, None);
    }

    #[test]
    fn only_a_content_close_reports_a_pick() {
        let mut m = menu();
        m.picked = Some(5);
        // Owner 0: nothing is posted, nothing panics; the pick is consumed either way.
        m.closed(CloseReason::Dismissed);
        assert_eq!(m.picked, None, "a dismissed menu forgets the pick");
        m.picked = Some(5);
        m.closed(CloseReason::Content);
        assert_eq!(m.picked, None);
    }
}
