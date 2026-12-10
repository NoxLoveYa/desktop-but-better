//! The confirmation after a display mode change (`docs/display-item.md` 6.3 and 6.4): "Keep these display settings?", the
//! count-down "Reverting in 15 s", and the buttons **Revert** and **Keep** (the focus is on Keep).
//!
//! The deadline belongs to the app (`crate::display::revert_deadline`, its one-shot timer reverts when it ends); the popup
//! only counts down what is left, one tick a second while it is visible, and never reverts by itself. The app opens it
//! (`Request::DisplayConfirm`, `App::open_confirm`) at the centre of the primary monitor's work area, active, and again
//! pinned after an outside click. It answers with `msgs::post_confirm`: Keep, Revert, or `Dismissed(token)` when it was
//! closed without an answer (an outside click, a focus loss, a display change); the token is the one
//! `crate::display::confirm_token` had when the popup was made, so the app ignores the close of a popup it replaced.
//!
//! Keys: Enter or Space presses the focused button, Escape reverts, Tab and the arrows move the focus.
use std::time::{Duration, Instant};

use dbb_glass::{Fill, RectF};
use dbb_win::{backdrop::Rect, text::TextStyle};

use super::super::{
    accent, measure, plan as plan_of, put_text, put_text_centred, IRect, Measurer, VK_DOWN,
    VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP, Z_PLATE,
};
use crate::display::{self, CONFIRM_ID};
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, px, Hc};
use crate::msgs::{self, Confirm as Answer};
use crate::popup::{CloseReason, Content, Event, Plan, Reply, TimerRequest};

const TITLE: &str = "Keep these display settings?";
const REVERT: &str = "Revert";
const KEEP: &str = "Keep";
/// The count-down's tick.
const TICK_MS: u32 = 1000;

// Sizes at 100 % scale, in device pixels [U: taste].
const MIN_W: i32 = 300;
const PAD: i32 = 14;
const TITLE_H: i32 = 28;
const LINE_H: i32 = 24;
const BTN_H: i32 = 32;
const BTN_PAD_X: i32 = 18;
const BTN_MIN_W: i32 = 84;
const GAP: i32 = 8;
const TITLE_PX: u32 = 14;

const QUAD_REVERT: usize = 0;
const QUAD_KEEP: usize = 1;
const TEXT_TITLE: usize = 0;
const TEXT_LINE: usize = 1;
const TEXT_REVERT: usize = 2;
const TEXT_KEEP: usize = 3;

/// The line under the title: the seconds left, rounded up ("Reverting in 15 s"); "Reverting now" at zero.
pub fn countdown_text(remaining: Duration) -> String {
    match remaining.as_millis().div_ceil(1000) {
        0 => "Reverting now".to_string(),
        secs => format!("Reverting in {secs} s"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Revert,
    Keep,
}

/// The boxes of the confirmation, in glass pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub title: IRect,
    pub line: IRect,
    pub revert: IRect,
    pub keep: IRect,
}

impl Layout {
    /// `text`: the widest of the title and the count-down; `button`: the widest button label.
    pub fn new(dpi: u32, text: i32, button: i32) -> Self {
        let (pad, gap) = (px(PAD, dpi), px(GAP, dpi));
        let btn_w = (button + 2 * px(BTN_PAD_X, dpi)).max(px(BTN_MIN_W, dpi));
        let w = px(MIN_W, dpi)
            .max(text + 2 * pad)
            .max(2 * btn_w + gap + 2 * pad);
        let row = |y: i32, h: i32| IRect {
            x: pad,
            y,
            w: w - 2 * pad,
            h,
        };
        let title = row(pad, px(TITLE_H, dpi));
        let line = row(title.y + title.h, px(LINE_H, dpi));
        let btn_y = line.y + line.h + gap;
        let btn_h = px(BTN_H, dpi);
        let keep = IRect {
            x: w - pad - btn_w,
            y: btn_y,
            w: btn_w,
            h: btn_h,
        };
        let revert = IRect {
            x: keep.x - gap - btn_w,
            ..keep
        };
        Self {
            w,
            h: btn_y + btn_h + pad,
            title,
            line,
            revert,
            keep,
        }
    }

    fn button_at(&self, x: i32, y: i32) -> Option<Button> {
        if self.keep.contains(x, y) {
            Some(Button::Keep)
        } else if self.revert.contains(x, y) {
            Some(Button::Revert)
        } else {
            None
        }
    }

    fn rect(&self, b: Button) -> IRect {
        match b {
            Button::Revert => self.revert,
            Button::Keep => self.keep,
        }
    }
}

/// What the confirmation reads and does outside itself.
#[derive(Clone, Copy)]
struct Hooks {
    now: fn() -> Instant,
    /// When the app reverts if nobody answers; `None` when no change waits (it was answered or reverted already).
    deadline: fn() -> Option<Instant>,
    /// Tells the app the answer; it only posts a message.
    answer: fn(Answer),
}

pub struct Confirm {
    layout: Layout,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    /// The number of this popup (`display::confirm_token`): a close without an answer is posted with it.
    token: u64,
    focus: Button,
    hover: Option<Button>,
    pressed: Option<Button>,
    /// The user answered (or the popup is closing): no more answers, no more expected changes.
    answered: bool,
    hooks: Hooks,
    measure: Measurer,
}

impl Confirm {
    /// The confirmation at the centre of `work` (the work area of the monitor it opens on, at `dpi`), counting down to
    /// `display::revert_deadline`. Its answers go to the app through `msgs::post_confirm`.
    pub fn new(work: Rect, dpi: u32) -> Self {
        let hooks = Hooks {
            now: Instant::now,
            deadline: display::revert_deadline,
            answer: msgs::post_confirm,
        };
        Self::with(work, dpi, display::confirm_token(), hooks, measure)
    }

    fn with(work: Rect, dpi: u32, token: u64, hooks: Hooks, measure: Measurer) -> Self {
        let s = style::styles(dpi);
        let title = title_style(dpi);
        let text = measure(TITLE, &title)
            .0
            .max(measure(&countdown_text(Duration::from_secs(99)), &s.label).0);
        let button = measure(REVERT, &s.label).0.max(measure(KEEP, &s.label).0);
        let layout = Layout::new(dpi, text, button);
        let (cx, cy) = ((work.left + work.right) / 2, (work.top + work.bottom) / 2);
        let left = (cx - layout.w / 2).clamp(work.left, (work.right - layout.w).max(work.left));
        let top = (cy - layout.h / 2).clamp(work.top, (work.bottom - layout.h).max(work.top));
        Self {
            layout,
            glass: Rect {
                left,
                top,
                right: left + layout.w,
                bottom: top + layout.h,
            },
            dpi,
            hc: style::system_hc(),
            token,
            focus: Button::Keep,
            hover: None,
            pressed: None,
            answered: false,
            hooks,
            measure,
        }
    }

    /// The time left before the app reverts; zero when nothing waits.
    fn remaining(&self) -> Duration {
        (self.hooks.deadline)().map_or(Duration::ZERO, |d| {
            d.saturating_duration_since((self.hooks.now)())
        })
    }

    fn button_at(&self, x: i32, y: i32) -> Option<Button> {
        self.layout
            .button_at(x - self.glass.left, y - self.glass.top)
    }

    /// Tells the app the answer (once) and closes.
    fn answer(&mut self, answer: Answer) -> Reply {
        if !self.answered {
            self.answered = true;
            (self.hooks.answer)(answer);
        }
        Reply {
            redraw: false,
            close: true,
            timer: TimerRequest::Cancel,
        }
    }

    fn press(&mut self, b: Button) -> Reply {
        self.answer(match b {
            Button::Keep => Answer::Keep,
            Button::Revert => Answer::Revert,
        })
    }

    /// The tick: the count-down changes; the timer goes on while there is time left.
    fn tick(&self) -> Reply {
        Reply {
            redraw: true,
            close: false,
            timer: if self.remaining().is_zero() {
                TimerRequest::Cancel
            } else {
                TimerRequest::Arm(TICK_MS)
            },
        }
    }

    fn key(&mut self, vk: u32) -> Option<Reply> {
        match vk {
            VK_ESCAPE => Some(self.answer(Answer::Revert)),
            VK_RETURN | VK_SPACE => Some(self.press(self.focus)),
            VK_TAB | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                self.focus = match self.focus {
                    Button::Keep => Button::Revert,
                    Button::Revert => Button::Keep,
                };
                Some(Reply {
                    redraw: true,
                    close: false,
                    timer: TimerRequest::Keep,
                })
            }
            _ => None,
        }
    }

    fn paint_button(
        &self,
        win: &mut GlassWindow,
        b: Button,
        origin: [f32; 2],
        pal: &style::Palette,
        (accent, on_accent): ([f32; 4], [f32; 4]),
    ) {
        let (quad, text, label) = match b {
            Button::Revert => (QUAD_REVERT, TEXT_REVERT, REVERT),
            Button::Keep => (QUAD_KEEP, TEXT_KEEP, KEEP),
        };
        let r = self.layout.rect(b);
        let down = self.pressed == Some(b);
        let lit = self.hover == Some(b) || (self.focus == b && b == Button::Revert);
        let fill = match b {
            Button::Keep if down => faded(accent, 0.75),
            Button::Keep if lit => faded(accent, 0.9),
            Button::Keep => accent,
            Button::Revert => pal.plate_of(down || lit),
        };
        let ink = if b == Button::Keep {
            on_accent
        } else {
            pal.text
        };
        win.set_quad(
            quad,
            QuadSpec {
                z: Z_PLATE,
                rect: r.shifted(origin),
                radius: px(style::ROW_RADIUS, self.dpi) as f32,
                fill: Fill::Solid(fill),
                image: None,
                opacity: 1.0,
            },
        );
        let label_style = style::styles(self.dpi).label;
        let size = (self.measure)(label, &label_style);
        let [cx, cy] = r.centre();
        put_text_centred(
            win,
            text,
            label,
            label_style,
            size,
            [origin[0] + cx, origin[1] + cy],
            ink,
        );
    }
}

fn title_style(dpi: u32) -> TextStyle {
    TextStyle::semibold(px(TITLE_PX as i32, dpi).max(1) as u32)
}

fn faded(c: [f32; 4], a: f32) -> [f32; 4] {
    style::faded(c, a)
}

impl Content for Confirm {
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
        let pal = style::palette(look, &self.hc);
        let accent = accent(look, &self.hc);
        let origin = [glass.x, glass.y];
        win.set_glass(0, glass, px(style::RADIUS, self.dpi) as f32);
        let label = style::styles(self.dpi).label;
        let title = title_style(self.dpi);
        let inset = px(PAD, self.dpi) as f32;
        let at = |r: IRect, h: i32| {
            [
                origin[0] + inset,
                origin[1] + r.y as f32 + (r.h - h) as f32 / 2.0,
            ]
        };
        let room = (self.layout.w - 2 * px(PAD, self.dpi)).max(1) as u32;
        put_text(
            win,
            TEXT_TITLE,
            TITLE,
            title.with_max_width(room),
            at(self.layout.title, (self.measure)("0", &title).1),
            pal.text,
        );
        put_text(
            win,
            TEXT_LINE,
            &countdown_text(self.remaining()),
            label.with_max_width(room),
            at(self.layout.line, (self.measure)("0", &label).1),
            pal.dim,
        );
        self.paint_button(win, Button::Revert, origin, &pal, accent);
        self.paint_button(win, Button::Keep, origin, &pal, accent);
    }

    fn event(&mut self, event: Event) -> Reply {
        let mut changed = false;
        match event {
            Event::MouseMove { x, y } => {
                let hit = self.button_at(x, y);
                changed = hit != self.hover;
                self.hover = hit;
            }
            Event::MouseDown { x, y, primary } => {
                let before = self.pressed;
                self.pressed = self.button_at(x, y).filter(|_| primary);
                changed = self.pressed != before;
            }
            Event::MouseUp { x, y, primary } => {
                if let Some(pressed) = self.pressed.take() {
                    if primary && self.button_at(x, y) == Some(pressed) {
                        return self.press(pressed);
                    }
                    changed = true;
                }
            }
            Event::CaptureLost => changed = self.pressed.take().is_some(),
            Event::Key(vk) => {
                if let Some(reply) = self.key(vk) {
                    return reply;
                }
            }
            Event::Timer => return self.tick(),
            Event::Wheel { .. }
            | Event::Char(_)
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

    /// The display changes that follow the switch do not close the question while the revert is pending.
    fn expects_system_change(&mut self, _: Option<u32>) -> bool {
        !self.answered && (self.hooks.deadline)().is_some()
    }

    /// The pinned list holds one confirmation, and the app closes it by this id.
    fn pin_id(&self) -> Option<&'static str> {
        Some(CONFIRM_ID)
    }

    fn opened(&mut self) -> TimerRequest {
        TimerRequest::Arm(TICK_MS)
    }

    /// No tick while nothing is on screen (a fullscreen app hides a pinned popup); it starts again with the popup.
    fn visibility(&mut self, shown: bool) -> TimerRequest {
        if shown {
            TimerRequest::Arm(TICK_MS)
        } else {
            TimerRequest::Cancel
        }
    }

    fn closed(&mut self, reason: CloseReason) {
        if reason == CloseReason::Dismissed && !self.answered {
            self.answered = true;
            (self.hooks.answer)(Answer::Dismissed(self.token));
        }
    }
}

#[cfg(test)]
mod tests;
