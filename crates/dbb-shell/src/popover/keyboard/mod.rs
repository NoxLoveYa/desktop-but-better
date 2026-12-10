//! The keyboard popover (`docs/status-items-extra.md` 4.9): the user's input methods, a check on the current one of the app
//! the user came from, and a pick that switches that app.
//!
//! One row per input method (at most [`MAX_ROWS`]; more adds "More in Settings…"): the code of the bar's item in a column,
//! the language name, and the layout name dimmed after it. A "Keyboard settings…" row ends the list. Both link rows open
//! `ms-settings:regionlanguage`.
//!
//! **Which window a pick switches.** The popover takes the foreground, so the window the user came from is read when the
//! popover is made (`crate::keyboard::front`: the last foreground window that is not ours). A pick closes the popover; the
//! host gives the foreground back to that window, and only then does [`Content::closed`] hand the switch over
//! (`crate::keyboard::pick`, which also schedules the re-reads at 60 and 250 ms). A **pinned** popover stays open and does not
//! hold the foreground: its pick ([`Pinnable::kept_open`]) switches the window of another program that is in front at that
//! moment. A pick on the current input method just closes.
//!
//! The list and the current layout are read when the popover is made, when it opens (`dbb_win::keyboard::refresh`, which
//! publishes only a list that differs) and on every `external_changed`, which the app calls on each `WM_APP_KEYBOARD` and
//! foreground change. Keys: Up, Down and Tab walk the rows, Enter or Space picks, Escape closes. The boxes ([`Layout`]), the
//! order of the controls and the answers to input are pure and unit-tested; the list, the layout read, the switch and the
//! opener of the settings page are injected.

use dbb_glass::{Alpha, RectF};
use dbb_win::{
    backdrop::Rect,
    glyph::{self, Glyph},
    keyboard::{match_entry, Entry, Hkl, State},
    text::TextStyle,
};
use windows::Win32::Foundation::HWND;

use super::{
    measure, pin::Pinnable, plan as plan_of, IRect, Measurer, VK_DOWN, VK_ESCAPE, VK_RETURN,
    VK_SPACE, VK_TAB, VK_UP,
};
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};

mod layout;
mod paint;

use layout::{find, order, step_focus, Layout, Target, MAX_ROWS};

/// What both link rows open.
pub const SETTINGS_PAGE: &str = "ms-settings:regionlanguage";
const TITLE: &str = "Keyboard";
const SETTINGS_LABEL: &str = "Keyboard settings…";
const MORE_LABEL: &str = "More in Settings…";

// Sizes at 100 % scale [U: taste]; the glass, its radius, its film, the row height and the text sizes are the menus'.
/// The width of the popover.
const WIDTH: i32 = 260;
/// The least width of the code column (a longer code, `EN-US`, widens it).
const CODE_W: i32 = 34;

// Slots of the window's content model.
const QUAD_PLATE: usize = 0;
const QUAD_CHECK: usize = 1;
const QUAD_SEP: usize = 2; // and the next
const IMAGE_CHECK: usize = 0;
const TEXT_TITLE: usize = 0;
const TEXT_MORE: usize = 1;
const TEXT_SETTINGS: usize = 2;
const TEXT_CODE: usize = 3; // MAX_ROWS slots
const TEXT_LANG: usize = TEXT_CODE + MAX_ROWS; // MAX_ROWS slots
const TEXT_NAME: usize = TEXT_LANG + MAX_ROWS; // MAX_ROWS slots

/// What the popover reads and does outside itself.
#[derive(Clone, Copy)]
struct Hooks {
    read: fn() -> State,
    /// The layout of the window (`0`: none).
    layout_of: fn(isize) -> Option<Hkl>,
    /// The window of another program that is in front now (`crate::keyboard::front`).
    front: fn() -> isize,
    /// Switches the window to the input method; `bool`: each window keeps its own (`State::per_window`).
    pick: fn(isize, &Entry, bool),
    open_settings: fn(&'static str),
    /// Read the list again (the popover is on screen).
    refresh: fn(),
}

pub struct Keyboard {
    state: State,
    /// The listed input method the front app uses now, if it is one of them.
    current: Option<usize>,
    /// The window the user came from, taken when the popover was made.
    target: isize,
    /// The input method a pick chose; the switch is handed over when the popover is gone (or, pinned, at once).
    pending: Option<Entry>,
    layout: Layout,
    anchor: Anchor,
    work: Rect,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    hover: Option<Target>,
    focus: Option<Target>,
    /// The control a press went down on (a click needs the release on the same one).
    pressed: Option<Target>,
    check_uploaded: bool,
    hooks: Hooks,
    measure: Measurer,
}

impl Keyboard {
    /// The popover under `anchor` on the monitor with work area `work`, showing the system's list now.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        let hooks = Hooks {
            read: dbb_win::keyboard::state,
            layout_of: read_layout,
            front: crate::keyboard::front,
            pick: crate::keyboard::pick,
            open_settings: crate::actions::open_target,
            refresh: dbb_win::keyboard::refresh,
        };
        Self::with(anchor, work, dpi, hooks, measure)
    }

    fn with(anchor: Anchor, work: Rect, dpi: u32, hooks: Hooks, measure: Measurer) -> Self {
        let state = (hooks.read)();
        let target = (hooks.front)();
        let layout = layout_of(&state, dpi, measure);
        let glass = place_of(anchor, &layout, work, dpi);
        Self {
            current: current_of(&hooks, &state, target),
            state,
            target,
            pending: None,
            layout,
            anchor,
            work,
            glass,
            dpi,
            hc: style::system_hc(),
            hover: None,
            focus: None,
            pressed: None,
            check_uploaded: false,
            hooks,
            measure,
        }
    }

    fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        self.layout
            .target_at(x - self.glass.left, y - self.glass.top)
    }

    /// Presses `t`. A listed input method other than the current one is kept for the switch and the popover closes (a pinned
    /// one stays open and switches at once, `kept_open`); the current one only closes it. The link rows open the settings
    /// page.
    fn activate(&mut self, t: Target) -> Reply {
        match t {
            Target::Entry(i) => {
                if self.current != Some(i) {
                    self.pending = self.state.entries.get(i).cloned();
                }
            }
            Target::More | Target::Settings => (self.hooks.open_settings)(SETTINGS_PAGE),
        }
        close()
    }

    /// Reads the list and the current layout again. The size follows the number of rows.
    fn reread(&mut self) -> Reply {
        let new = (self.hooks.read)();
        let current = current_of(&self.hooks, &new, (self.hooks.front)());
        if self.state.shown() && !new.shown() {
            // Nothing to switch to any more: the item is gone with it.
            return close();
        }
        if new == self.state && current == self.current {
            return Reply::IDLE;
        }
        let focused = match self.focus {
            Some(Target::Entry(i)) => self.state.entries.get(i).cloned(),
            _ => None,
        };
        let listed = new.entries != self.state.entries;
        self.state = new;
        self.current = current;
        if listed {
            self.relayout(focused);
        }
        Reply {
            redraw: true,
            close: false,
            timer: TimerRequest::Keep,
        }
    }

    /// The list changed: the boxes and the glass follow it; a press and the hover belong to the old rows and are dropped, the
    /// focus follows its input method (`focused`) to its new row.
    fn relayout(&mut self, focused: Option<Entry>) {
        let layout = layout_of(&self.state, self.dpi, self.measure);
        if layout != self.layout {
            self.layout = layout;
            self.glass = place_of(self.anchor, &self.layout, self.work, self.dpi);
        }
        self.hover = None;
        self.pressed = None;
        self.focus = match (self.focus, focused) {
            (Some(Target::Entry(_)), moved) => moved
                .and_then(|e| find(&self.state.entries, &e))
                .map(Target::Entry),
            (other, _) => other,
        }
        .filter(|t| order(self.state.entries.len()).contains(t));
    }

    /// Uploads the check mark once.
    fn set_glyphs(&mut self, win: &mut GlassWindow) {
        if self.check_uploaded {
            return;
        }
        let side = px(style::ICON, self.dpi).max(1) as u32;
        if let Some(img) = glyph::rasterize(Glyph::Check, side) {
            match win.set_image(IMAGE_CHECK, &img.rgba, side, side, Alpha::Straight) {
                Ok(()) => self.check_uploaded = true,
                Err(e) => log::warn!("keyboard popover: check glyph: {e}"),
            }
        }
    }

    /// Hands the pending switch over, to `target`.
    fn switch_to(&mut self, target: isize) {
        if let Some(entry) = self.pending.take() {
            (self.hooks.pick)(target, &entry, self.state.per_window);
        }
    }
}

/// The popover is done.
fn close() -> Reply {
    Reply {
        redraw: false,
        close: true,
        timer: TimerRequest::Keep,
    }
}

/// The layout of `window` (`0`: none).
fn read_layout(window: isize) -> Option<Hkl> {
    (window != 0)
        .then(|| dbb_win::keyboard::current(HWND(window as *mut _)))
        .flatten()
}

/// The entry the layout of `window` stands for.
fn current_of(hooks: &Hooks, state: &State, window: isize) -> Option<usize> {
    (hooks.layout_of)(window).and_then(|hkl| match_entry(&state.entries, hkl))
}

fn layout_of(state: &State, dpi: u32, measure: Measurer) -> Layout {
    let bold = TextStyle::semibold(style::styles(dpi).label.px);
    let widest = state
        .entries
        .iter()
        .take(MAX_ROWS)
        .map(|e| measure(&e.code, &bold).0)
        .max()
        .unwrap_or(0);
    Layout::new(dpi, widest, state.entries.len())
}

fn place_of(anchor: Anchor, layout: &Layout, work: Rect, dpi: u32) -> Rect {
    place::place(
        anchor,
        (layout.w, layout.h),
        work,
        px(style::ANCHOR_GAP, dpi),
    )
}

impl Content for Keyboard {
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
        self.set_glyphs(win);
        let plated = self.paint_plate(win, origin, &pal);
        self.paint_title(win, origin, &pal);
        self.paint_separators(win, origin, &pal);
        self.paint_entries(win, origin, &pal, plated);
        self.paint_links(win, origin, &pal, plated);
    }

    fn event(&mut self, event: Event) -> Reply {
        let mut changed = false;
        match event {
            Event::MouseMove { x, y } => {
                let hit = self.target_at(x, y);
                if hit != self.hover {
                    self.hover = hit;
                    changed = true;
                }
            }
            Event::MouseDown { x, y, primary } => {
                let before = self.pressed.is_some();
                self.pressed = self.target_at(x, y).filter(|_| primary);
                // The plate takes its pressed colour (or goes back to the hover one: another button went down).
                changed |= self.pressed.is_some() || before;
            }
            Event::MouseUp { x, y, primary } => {
                if let Some(pressed) = self.pressed.take() {
                    if primary && self.target_at(x, y) == Some(pressed) {
                        let reply = self.activate(pressed);
                        return Reply {
                            redraw: true,
                            ..reply
                        };
                    }
                    // The pressed plate goes back to the hover one, whatever the button.
                    changed = true;
                }
            }
            Event::CaptureLost => changed |= self.pressed.take().is_some(),
            Event::Key(vk) => match vk {
                VK_ESCAPE => return close(),
                VK_TAB | VK_DOWN | VK_UP => {
                    let step = if vk == VK_UP { -1 } else { 1 };
                    let next = step_focus(&order(self.state.entries.len()), self.focus, step);
                    if next != self.focus {
                        self.focus = next;
                        changed = true;
                    }
                }
                VK_RETURN | VK_SPACE => {
                    if let Some(t) = self.focus {
                        return self.activate(t);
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

    fn external_changed(&mut self) -> Reply {
        self.reread()
    }

    fn opened(&mut self) -> TimerRequest {
        crate::keyboard::set_popover(true);
        // The list may have changed since the worker read it (a layout added in Settings): read it again.
        (self.hooks.refresh)();
        TimerRequest::Keep
    }

    /// The popover is gone and the foreground is back with the window the user came from: the switch is handed over.
    fn closed(&mut self, _: CloseReason) {
        crate::keyboard::set_popover(false);
        self.switch_to(self.target);
    }
}

impl Pinnable for Keyboard {
    fn id(&self) -> &'static str {
        "keyboard"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }

    /// A pinned popover does not close on a pick and does not hold the foreground: the switch goes to the window of another
    /// program that is in front now.
    fn kept_open(&mut self) {
        let front = (self.hooks.front)();
        self.switch_to(front);
    }
}

#[cfg(test)]
mod tests;
