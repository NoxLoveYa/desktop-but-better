//! The stats popover (`docs/status-items-extra.md` 6.5): a block per value that works (CPU, memory, the GPU with its adapter's
//! name, its temperature, the network), each with its reading and a graph of the last minute, and a "Task Manager…" row.
//!
//! While it is on the screen the sampling gate reads every second, every value (`crate::stats::set_popover`); the app wakes it
//! with `external_changed` on each tick, and it reads `dbb_win::stats::history` again. Nothing here polls. A value whose
//! source failed is left out; the others show a dash until the first reading comes. Keys: Tab, Up and Down focus the Task
//! Manager row, Enter or Space presses it, Escape closes. The boxes ([`Layout`]), the rows and the bars ([`graph`]) are pure
//! and unit-tested; the system is injected.

use std::time::{Duration, Instant};

use dbb_glass::RectF;
use dbb_win::backdrop::Rect;
use dbb_win::stats::{Info, Sample};

use super::{
    measure, pin::Pinnable, plan as plan_of, IRect, Measurer, VK_DOWN, VK_ESCAPE, VK_RETURN,
    VK_SPACE, VK_TAB, VK_UP,
};
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};

mod graph;
mod layout;
mod paint;

use graph::{Row, Source};
use layout::{Layout, Section};

const TITLE: &str = "System";
const TASK_LABEL: &str = "Task Manager…";
/// What "Task Manager…" starts (`ShellExecuteExW` finds it on the path).
const TASK_MANAGER: &str = "taskmgr.exe";

// Sizes at 100 % scale, in device pixels [U: taste]; the glass, its radius, its film, the row height and the text sizes are
// the menus'.
const WIDTH: i32 = 300;
const SECTION_HEAD_H: i32 = 24;
/// The adapter's line under the GPU's head.
const SUB_H: i32 = 16;
const GRAPH_H: i32 = 28;
const SECTION_GAP: i32 = 8;
const TRACK_RADIUS: i32 = 4;

// Slots of the window's content model, clear of the pin button's (900 and up).
const QUAD_PLATE: usize = 0;
const QUAD_SEP: usize = 1;
/// And one more per section.
const QUAD_TRACK: usize = 2;
/// The bars: two series of `SLOTS` quads per section.
const QUAD_BARS: usize = 10;
const TEXT_TITLE: usize = 0;
/// Three per section: the name, the reading, the adapter line.
const TEXT_SECTION: usize = 1;
const TEXT_TASK: usize = 16;

/// What the popover reads and does outside itself.
#[derive(Clone, Copy)]
struct Hooks {
    history: fn() -> Vec<Sample>,
    info: fn() -> Info,
    now: fn() -> Instant,
    /// The bar's sampling interval.
    interval: fn() -> Duration,
    /// The temperatures are in °F (`top_bar.stats_temp_unit`).
    fahrenheit: fn() -> bool,
    /// The stats service runs (the setting is on); the popover closes when it does not.
    running: fn() -> bool,
    open_task_manager: fn(),
}

fn open_task_manager() {
    crate::actions::open_target(TASK_MANAGER);
}

pub struct Stats {
    rows: Vec<Row>,
    layout: Layout,
    /// The widest name and reading side by side, measured once: the width does not follow the readings.
    text_w: i32,
    anchor: Anchor,
    work: Rect,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    hover: bool,
    focus: bool,
    /// A press went down on the Task Manager row (a click needs the release on it).
    pressed: bool,
    hooks: Hooks,
    measure: Measurer,
}

impl Stats {
    /// The popover under `anchor` on the monitor with work area `work`, showing what the worker has read so far.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        let hooks = Hooks {
            history: dbb_win::stats::history,
            info: dbb_win::stats::info,
            now: Instant::now,
            interval: crate::stats::interval,
            fahrenheit: crate::stats::fahrenheit,
            running: dbb_win::stats::running,
            open_task_manager,
        };
        Self::with(anchor, work, dpi, hooks, measure)
    }

    fn with(anchor: Anchor, work: Rect, dpi: u32, hooks: Hooks, measure: Measurer) -> Self {
        let text_w = widest_line(dpi, measure);
        let rows = rows_of(&hooks);
        let layout = layout_of(&rows, dpi, text_w);
        let glass = place_glass(anchor, work, dpi, &layout);
        Self {
            rows,
            layout,
            text_w,
            anchor,
            work,
            glass,
            dpi,
            hc: style::system_hc(),
            hover: false,
            focus: false,
            pressed: false,
            hooks,
            measure,
        }
    }

    fn on_task(&self, x: i32, y: i32) -> bool {
        self.layout.on_task(x - self.glass.left, y - self.glass.top)
    }

    /// Starts Task Manager; the popover closes.
    fn open_task_manager(&mut self) -> Reply {
        (self.hooks.open_task_manager)();
        Reply {
            redraw: false,
            close: true,
            timer: TimerRequest::Keep,
        }
    }

    /// Reads the samples again. The size follows the blocks that are shown.
    fn reread(&mut self) -> Reply {
        if !(self.hooks.running)() {
            // The setting went off: the item is gone, so is the popover.
            return Reply {
                redraw: false,
                close: true,
                timer: TimerRequest::Keep,
            };
        }
        let rows = rows_of(&self.hooks);
        if rows == self.rows {
            return Reply::IDLE;
        }
        let layout = layout_of(&rows, self.dpi, self.text_w);
        self.rows = rows;
        if layout != self.layout {
            self.glass = place_glass(self.anchor, self.work, self.dpi, &layout);
            self.layout = layout;
            self.hover = false;
            self.pressed = false;
        }
        Reply {
            redraw: true,
            close: false,
            timer: TimerRequest::Keep,
        }
    }
}

/// The blocks to show now.
fn rows_of(hooks: &Hooks) -> Vec<Row> {
    let history = (hooks.history)();
    let info = (hooks.info)();
    graph::rows(&Source {
        history: &history,
        info: &info,
        now: (hooks.now)(),
        interval: (hooks.interval)(),
        fahrenheit: (hooks.fahrenheit)(),
    })
}

fn layout_of(rows: &[Row], dpi: u32, text_w: i32) -> Layout {
    let blocks: Vec<(Section, bool)> = rows
        .iter()
        .map(|r| (r.section, !r.sub.is_empty()))
        .collect();
    Layout::new(dpi, &blocks, text_w)
}

fn place_glass(anchor: Anchor, work: Rect, dpi: u32, layout: &Layout) -> Rect {
    place::place(
        anchor,
        (layout.w, layout.h),
        work,
        px(style::ANCHOR_GAP, dpi),
    )
}

/// The widest a name and its reading are together over all the values.
fn widest_line(dpi: u32, measure: Measurer) -> i32 {
    let label = style::styles(dpi).label;
    Section::ALL
        .into_iter()
        .map(|s| measure(s.name(), &label).0 + measure(s.widest(), &label).0)
        .max()
        .unwrap_or(0)
}

impl Content for Stats {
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
        let origin = [glass.x, glass.y];
        win.set_glass(0, glass, px(style::RADIUS, self.dpi) as f32);
        let lit = self.paint_plate(win, origin, &pal);
        self.paint_title(win, origin, &pal);
        self.paint_blocks(win, origin, &pal);
        self.paint_separator(win, origin, &pal);
        self.paint_task(win, origin, &pal, lit);
    }

    fn event(&mut self, event: Event) -> Reply {
        let mut changed = false;
        match event {
            Event::MouseMove { x, y } => {
                let hit = self.on_task(x, y);
                changed = hit != self.hover;
                self.hover = hit;
            }
            Event::MouseDown { x, y, primary } => {
                let before = self.pressed;
                self.pressed = primary && self.on_task(x, y);
                changed = self.pressed || before;
            }
            Event::MouseUp { x, y, primary } => {
                let pressed = std::mem::take(&mut self.pressed);
                if primary && pressed && self.on_task(x, y) {
                    return self.open_task_manager();
                }
                changed = pressed;
            }
            Event::CaptureLost => changed = std::mem::take(&mut self.pressed),
            Event::Key(vk) => match vk {
                VK_ESCAPE => {
                    return Reply {
                        redraw: false,
                        close: true,
                        timer: TimerRequest::Keep,
                    }
                }
                // The Task Manager row is the only control: every walking key lands on it.
                VK_TAB | VK_DOWN | VK_UP => {
                    changed = !self.focus;
                    self.focus = true;
                }
                VK_RETURN | VK_SPACE if self.focus => return self.open_task_manager(),
                _ => {}
            },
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

    fn external_changed(&mut self) -> Reply {
        self.reread()
    }

    fn opened(&mut self) -> TimerRequest {
        crate::stats::set_popover(true);
        TimerRequest::Keep
    }

    /// A pinned popover went off the screen behind a fullscreen app, or came back: nobody looks at it while it is gone.
    fn visibility(&mut self, shown: bool) -> TimerRequest {
        crate::stats::set_popover(shown);
        TimerRequest::Keep
    }

    fn closed(&mut self, _: CloseReason) {
        crate::stats::set_popover(false);
    }
}

impl Pinnable for Stats {
    fn id(&self) -> &'static str {
        "stats"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }
}

#[cfg(test)]
mod tests;
