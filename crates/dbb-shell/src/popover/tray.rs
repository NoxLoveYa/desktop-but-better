//! The tray popover (docs/visual-design.md 4, M3, docs/shell-design.md 6.5): the icons of the background apps in a grid,
//! under the `^` chevron of the top bar. Only with `top_bar.tray` on (the host, `crate::tray`).
//!
//! ```text
//! +-------------------------------------+
//! | Dropbox: up to date            (pin)|   the tip of the icon under the pointer (ours, not the standard tooltip)
//! |-------------------------------------|
//! |  [ic] [ic] [ic] [ic] [ic] [ic]      |   a plate under the one under the pointer or focused
//! |  [ic] [ic]                          |
//! +-------------------------------------+
//! ```
//!
//! **What an app is sent** (`dbb_win::tray::table`, [`crate::tray::Delivery`]): a hover sends `WM_MOUSEMOVE` once when the
//! pointer enters the icon, and a version 4 icon without `NIF_SHOWTIP` also `NIN_POPUPOPEN` after [`HOVER_DWELL_MS`] and
//! `NIN_POPUPCLOSE` when the pointer leaves (or the popover closes); a left click (release on the icon the press went down
//! on) sends the version's click events (`WM_LBUTTONDOWN`, `WM_LBUTTONUP`, and `NIN_SELECT` after them for version 4; the second
//! click on the same icon within the double-click time sends `WM_LBUTTONDBLCLK` instead of the down), a right click
//! `WM_RBUTTONDOWN`, `WM_RBUTTONUP` and, for version 4, `WM_CONTEXTMENU`. Enter and Space select (`NIN_KEYSELECT` for version 4),
//! the menu key opens the icon's menu (`WM_CONTEXTMENU` for version 4: a key is no mouse).
//!
//! **Who closes first.** A click that sends something closes the popover in the same turn (a pinned one stays, as with every
//! pick) and the order is fixed: 1. the popover closes **without giving the foreground back** to the window it came from
//! ([`Content::gives_foreground`]: the app is about to take it for its menu, and a restore between the grant and the app's
//! `SetForegroundWindow`, or after it, made the menu open behind the user's window or close at once: the right click that
//! "sometimes does not pop"); 2. [`Content::closed`] allows the app's process to take the foreground
//! (`AllowSetForegroundWindow`; only for a click or a key, never a hover); 3. it posts the callbacks (`crate::tray::deliver`,
//! one debug line says what was posted). The app handles them on its own thread afterwards, so its menu or window opens
//! with our glass already gone. A pinned popover has no close: the same grant and posts come at once.
//!
//! The icons are read when the popover opens and again on every `external_changed` (the host posted a change). Nothing
//! here polls. The boxes ([`Layout`]) and the answers to input are pure and unit-tested; the icons, the delivery and the
//! clock are injected.

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::backdrop::Rect;

use dbb_win::tray::table::{
    click_events, key_events, wants_popup_events, Button, IconKey, NIN_POPUPCLOSE, NIN_POPUPOPEN,
    WM_MOUSEMOVE,
};

use super::{
    measure, pin::Pinnable, pin_box, pin_room, plan as plan_of, put_text, IRect, Measurer, VK_DOWN,
    VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP, Z_ICON,
    Z_PLATE,
};
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};
use crate::tray::{Delivery, IconView};

/// The menu key (`VK_APPS`): the focused icon's context menu.
const VK_APPS: u32 = 0x5D;
const HEADER_HINT: &str = "Background apps";
/// What the header says for an icon whose tip is empty.
const UNTITLED: &str = "Untitled";

// Sizes at 100 % scale, in device pixels [U: taste]; the glass, its radius, its film, the row height and the text sizes are
// the menus'.
const MIN_W: i32 = 240;
/// One icon's cell (the plate's size) and the picture in it.
const CELL: i32 = 36;
const ICON_PX: i32 = 20;
/// Up to this many icons a row has [`COLS`], more make it [`COLS_MANY`] wide.
const FEW: usize = 18;
const COLS: usize = 6;
const COLS_MANY: usize = 8;
/// More icons than this are not shown (the popover would not fit a screen); the rest are still hosted.
pub const MAX_SHOWN: usize = 64;
/// How long the pointer rests on a version 4 icon before it gets `NIN_POPUPOPEN` [U: the shell's own delay is not documented].
pub const HOVER_DWELL_MS: u32 = 400;

// Slots of the window's content model.
const QUAD_PLATE: usize = 0;
const QUAD_SEP: usize = 1;
const QUAD_ICON: usize = 2; // MAX_SHOWN slots
const IMAGE_ICON: usize = 0; // MAX_SHOWN slots
const TEXT_TIP: usize = 0;

/// How many icons a row holds when `count` are shown.
pub fn columns(count: usize) -> usize {
    (if count <= FEW { COLS } else { COLS_MANY })
        .min(count)
        .max(1)
}

/// Where everything is, in glass pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    /// The first row: the tip on the left, the pin at the right end.
    pub header: IRect,
    pub separator: IRect,
    /// One cell per icon, row by row.
    pub cells: Vec<IRect>,
    pub cols: usize,
    pub pin: IRect,
}

impl Layout {
    /// `count` icons (at least one cell row is made); `hint_w`: the width of the header's resting text.
    pub fn new(dpi: u32, count: usize, hint_w: i32) -> Self {
        let count = count.min(MAX_SHOWN);
        let (pad, inset) = (px(style::PAD, dpi), px(style::ROW_PAD_X, dpi));
        let cols = columns(count);
        let cell = px(CELL, dpi);
        let grid_w = cols as i32 * cell;
        let header_min = 2 * (pad + inset) + hint_w + pin_room(dpi);
        let w = px(MIN_W, dpi)
            .max(2 * pad + grid_w)
            .max(header_min.min(px(style::MAX_WIDTH, dpi)));
        let header = IRect {
            x: pad,
            y: pad,
            w: w - 2 * pad,
            h: px(style::ROW_H, dpi),
        };
        let separator = IRect {
            x: pad,
            y: header.y + header.h,
            w: w - 2 * pad,
            h: px(style::SEPARATOR_H, dpi),
        };
        let x0 = pad + (w - 2 * pad - grid_w) / 2;
        let y0 = separator.y + separator.h;
        let cells: Vec<IRect> = (0..count)
            .map(|i| IRect {
                x: x0 + (i % cols) as i32 * cell,
                y: y0 + (i / cols) as i32 * cell,
                w: cell,
                h: cell,
            })
            .collect();
        let rows = count.div_ceil(cols).max(1) as i32;
        Self {
            w,
            h: y0 + rows * cell + pad,
            header,
            separator,
            cells,
            cols,
            pin: pin_box(header, dpi),
        }
    }

    /// The icon under a point of the glass.
    pub fn icon_at(&self, x: i32, y: i32) -> Option<usize> {
        self.cells.iter().position(|c| c.contains(x, y))
    }

    /// The picture's box inside a cell (centred), `icon` pixels on a side.
    pub fn picture(&self, i: usize, icon: i32) -> IRect {
        let c = self.cells[i];
        IRect {
            x: c.x + (c.w - icon) / 2,
            y: c.y + (c.h - icon) / 2,
            w: icon,
            h: icon,
        }
    }

    /// The cell of the icon one step on in `dir` from `from`, staying inside the grid: `Left`/`Right` walk the row and carry
    /// on into the next, `Up`/`Down` keep the column.
    pub fn step(&self, from: usize, dir: Step) -> usize {
        let n = self.cells.len();
        if n == 0 {
            return 0;
        }
        match dir {
            Step::Prev => from.saturating_sub(1),
            Step::Next => (from + 1).min(n - 1),
            Step::Up => {
                if from >= self.cols {
                    from - self.cols
                } else {
                    from
                }
            }
            Step::Down => {
                if from + self.cols < n {
                    from + self.cols
                } else {
                    from
                }
            }
            Step::First => 0,
            Step::Last => n - 1,
        }
    }
}

/// A move of the keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Prev,
    Next,
    Up,
    Down,
    First,
    Last,
}

/// What the popover reads and does outside itself.
#[derive(Clone, Copy)]
struct Hooks {
    read: fn() -> Vec<IconView>,
    deliver: fn(&Delivery),
    /// `top_bar.tray` is on; the popover closes when it is not.
    enabled: fn() -> bool,
    /// A monotonic clock in milliseconds (the double click), wrapping.
    now_ms: fn() -> u32,
    double_click_ms: fn() -> u32,
}

pub struct Tray {
    icons: Vec<IconView>,
    layout: Layout,
    anchor: Anchor,
    work: Rect,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    hover: Option<usize>,
    focus: Option<usize>,
    /// The icon and button a press went down on (a click needs the release on the same icon).
    pressed: Option<(usize, bool)>,
    /// The icon of the last left click and when (the double-click rule).
    last_click: Option<(IconKey, u32)>,
    /// The icon that was sent `NIN_POPUPOPEN` and is owed a `NIN_POPUPCLOSE`.
    popup_open: Option<IconKey>,
    /// The callbacks of the click or key that closes the popover: posted by [`Content::closed`], after the host has decided
    /// not to give the foreground back (a pinned popover posts them at once, [`Pinnable::kept_open`]).
    pending: Option<Delivery>,
    /// The hash of the picture each image slot holds (0: none).
    uploaded: Vec<u64>,
    hooks: Hooks,
    measure: Measurer,
}

fn now_ms() -> u32 {
    // SAFETY: a plain call.
    unsafe { windows::Win32::System::SystemInformation::GetTickCount() }
}

fn double_click_ms() -> u32 {
    // SAFETY: a plain call.
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() }
}

fn deliver(d: &Delivery) {
    crate::tray::deliver(d);
}

fn enabled() -> bool {
    crate::tray::hosting()
}

impl Tray {
    /// The popover under `anchor` on the monitor with work area `work`, showing the icons now.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        let hooks = Hooks {
            read: crate::tray::snapshot,
            deliver,
            enabled,
            now_ms,
            double_click_ms,
        };
        Self::with(anchor, work, dpi, hooks, measure)
    }

    fn with(anchor: Anchor, work: Rect, dpi: u32, hooks: Hooks, measure: Measurer) -> Self {
        let mut icons = (hooks.read)();
        icons.truncate(MAX_SHOWN);
        let layout = layout_of(&icons, dpi, measure);
        let glass = place::place(
            anchor,
            (layout.w, layout.h),
            work,
            px(style::ANCHOR_GAP, dpi),
        );
        Self {
            icons,
            layout,
            anchor,
            work,
            glass,
            dpi,
            hc: style::system_hc(),
            hover: None,
            focus: None,
            pressed: None,
            last_click: None,
            popup_open: None,
            pending: None,
            uploaded: Vec::new(),
            hooks,
            measure,
        }
    }

    fn icon_at(&self, x: i32, y: i32) -> Option<usize> {
        self.layout.icon_at(x - self.glass.left, y - self.glass.top)
    }

    /// The screen point of the middle of icon `i`: what version 4 apps get as the anchor of their menu or pop-up.
    fn anchor_of(&self, i: usize) -> (i32, i32) {
        let [x, y] = self.layout.cells[i].centre();
        (self.glass.left + x as i32, self.glass.top + y as i32)
    }

    fn delivery(&self, i: usize, events: Vec<u32>) -> Delivery {
        let v = &self.icons[i];
        Delivery {
            hwnd: v.hwnd,
            pid: v.pid,
            callback_msg: v.callback_msg,
            uid: v.uid,
            version: v.version,
            events,
            anchor: self.anchor_of(i),
        }
    }

    fn send(&self, i: usize, events: Vec<u32>) {
        (self.hooks.deliver)(&self.delivery(i, events));
    }

    /// The pointer moved to icon `to` (or off the icons): the old one is done with (`NIN_POPUPCLOSE` when it was sent
    /// `NIN_POPUPOPEN`), the new one gets `WM_MOUSEMOVE` and, for a version 4 icon that draws its own tip, the dwell timer.
    fn hover_to(&mut self, to: Option<usize>) -> TimerRequest {
        self.close_popup();
        self.hover = to;
        let Some(i) = to else {
            return TimerRequest::Cancel;
        };
        self.send(i, vec![WM_MOUSEMOVE]);
        let v = &self.icons[i];
        if wants_popup_events(v.version, v.show_tip) {
            TimerRequest::Arm(HOVER_DWELL_MS)
        } else {
            TimerRequest::Cancel
        }
    }

    /// `NIN_POPUPCLOSE` for the icon that was sent `NIN_POPUPOPEN`, if it is still there.
    fn close_popup(&mut self) {
        let Some(key) = self.popup_open.take() else {
            return;
        };
        if let Some(i) = self.icons.iter().position(|v| v.key == key) {
            self.send(i, vec![NIN_POPUPCLOSE]);
        }
    }

    /// The release of a click on icon `i` with `primary` (the left button) or the other: the events are kept for the close
    /// (see [`Tray::pending`]), and the popover closes.
    fn click(&mut self, i: usize, primary: bool) -> Reply {
        let double = primary && self.is_double(i);
        let button = if primary { Button::Left } else { Button::Right };
        self.pending = Some(self.delivery(i, click_events(self.icons[i].version, button, double)));
        self.last_click = primary.then(|| (self.icons[i].key.clone(), (self.hooks.now_ms)()));
        // The popup after the menu or window of the app opens: ours is already closing.
        self.popup_open = None;
        Reply {
            redraw: false,
            close: true,
            timer: TimerRequest::Cancel,
        }
    }

    /// Posts the callbacks of the click or key that closed the popover (or, pinned, left it open), if any.
    fn flush(&mut self) {
        if let Some(d) = self.pending.take() {
            (self.hooks.deliver)(&d);
        }
    }

    fn is_double(&self, i: usize) -> bool {
        match &self.last_click {
            Some((key, at)) => {
                *key == self.icons[i].key
                    && (self.hooks.now_ms)().wrapping_sub(*at) <= (self.hooks.double_click_ms)()
            }
            None => false,
        }
    }

    /// Enter, Space (`Button::Left`) or the menu key (`Button::Right`) on the focused icon.
    fn key_activate(&mut self, button: Button) -> Reply {
        let Some(i) = self.focus.filter(|i| *i < self.icons.len()) else {
            return Reply::IDLE;
        };
        self.pending = Some(self.delivery(i, key_events(self.icons[i].version, button)));
        self.popup_open = None;
        Reply {
            redraw: false,
            close: true,
            timer: TimerRequest::Cancel,
        }
    }

    /// Reads the icons again. The size follows their number; the popover closes when the host is off or nothing is left.
    fn reread(&mut self) -> Reply {
        let mut new = (self.hooks.read)();
        new.truncate(MAX_SHOWN);
        if !(self.hooks.enabled)() || new.is_empty() {
            // The setting went off, or the last icon went away: the chevron is gone, so is the popover.
            return Reply {
                redraw: false,
                close: true,
                timer: TimerRequest::Cancel,
            };
        }
        if new == self.icons {
            return Reply::IDLE;
        }
        // The icon under the pointer or the focus is followed by its key; the index may have moved.
        let keep = |at: Option<usize>, old: &[IconView]| {
            at.and_then(|i| old.get(i))
                .and_then(|v| new.iter().position(|n| n.key == v.key))
        };
        let (hover, focus) = (keep(self.hover, &self.icons), keep(self.focus, &self.icons));
        let popup = self
            .popup_open
            .take()
            .filter(|k| new.iter().any(|v| v.key == *k));
        let old = std::mem::replace(&mut self.icons, new);
        // An icon that went away while its pop-up was open cannot be told: its window is probably gone with it.
        let _ = old;
        self.popup_open = popup;
        let layout = layout_of(&self.icons, self.dpi, self.measure);
        if layout != self.layout {
            self.layout = layout;
            self.glass = place::place(
                self.anchor,
                (self.layout.w, self.layout.h),
                self.work,
                px(style::ANCHOR_GAP, self.dpi),
            );
            self.uploaded.clear();
        }
        self.hover = hover;
        self.focus = focus;
        self.pressed = None;
        Reply {
            redraw: true,
            close: false,
            timer: TimerRequest::Keep,
        }
    }

    /// The header's text: the tip of the icon under the pointer (or focused), else a resting line.
    fn header_text(&self) -> String {
        match self.hover.or(self.focus).and_then(|i| self.icons.get(i)) {
            Some(v) => tip_line(&v.tip),
            None => HEADER_HINT.to_owned(),
        }
    }

    /// Puts each icon's picture in its image slot, again only when it changed.
    fn upload(&mut self, win: &mut GlassWindow) {
        if self.uploaded.len() != self.icons.len() {
            // Slots past the new count are emptied.
            for slot in self.icons.len()..self.uploaded.len() {
                win.clear_image(IMAGE_ICON + slot);
            }
            self.uploaded.resize(self.icons.len(), 0);
        }
        for (i, v) in self.icons.iter().enumerate() {
            let Some(img) = &v.image else {
                if self.uploaded[i] != 0 {
                    win.clear_image(IMAGE_ICON + i);
                    self.uploaded[i] = 0;
                }
                continue;
            };
            if self.uploaded[i] == img.hash {
                continue;
            }
            match win.set_image(IMAGE_ICON + i, &img.rgba, img.w, img.h, Alpha::Straight) {
                Ok(()) => self.uploaded[i] = img.hash,
                Err(e) => log::warn!("tray popover: picture of {:?}: {e}", v.tip),
            }
        }
    }
}

/// The tip as one line: its lines, trimmed and joined; "Untitled" when there is none.
pub fn tip_line(tip: &str) -> String {
    let parts: Vec<&str> = tip
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if parts.is_empty() {
        UNTITLED.to_owned()
    } else {
        parts.join(" \u{b7} ")
    }
}

fn layout_of(icons: &[IconView], dpi: u32, measure: Measurer) -> Layout {
    let label = style::styles(dpi).label;
    Layout::new(dpi, icons.len(), measure(HEADER_HINT, &label).0)
}

impl Content for Tray {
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
        self.upload(win);
        let measure = self.measure;
        let label = style::styles(dpi).label;
        let solid =
            |z: i32, rect: RectF, radius: f32, fill: [f32; 4], image: Option<usize>| QuadSpec {
                z,
                rect,
                radius,
                fill: Fill::Solid(fill),
                image,
                opacity: 1.0,
            };

        // The plate under the icon the pointer is on (or, without a pointer, the focused one), stronger while pressed.
        let lit = self
            .hover
            .or(self.focus)
            .filter(|i| *i < self.layout.cells.len());
        match lit {
            Some(i) => {
                let pressed = self.pressed.is_some_and(|(p, primary)| p == i && primary);
                win.set_quad(
                    QUAD_PLATE,
                    solid(
                        Z_PLATE,
                        self.layout.cells[i].shifted(origin),
                        px(style::ROW_RADIUS, dpi) as f32,
                        pal.plate_of(pressed),
                        None,
                    ),
                );
            }
            None => win.clear_quad(QUAD_PLATE),
        }

        // The pictures. An icon without one (the app gave none, or it could not be read) is a dim disc.
        let side = px(ICON_PX, dpi);
        for (i, v) in self.icons.iter().enumerate() {
            let rect = self.layout.picture(i, side).shifted(origin);
            if v.image.is_some() {
                // White fill: the picture's own colours (the quad's fill tints the texel).
                win.set_quad(
                    QUAD_ICON + i,
                    solid(
                        Z_ICON,
                        rect,
                        0.0,
                        [1.0, 1.0, 1.0, 1.0],
                        Some(IMAGE_ICON + i),
                    ),
                );
            } else {
                win.set_quad(
                    QUAD_ICON + i,
                    solid(Z_ICON, rect, side as f32 / 2.0, pal.dim, None),
                );
            }
        }
        for i in self.icons.len()..MAX_SHOWN {
            win.clear_quad(QUAD_ICON + i);
        }

        // The separator under the header.
        let inset = px(style::ROW_PAD_X, dpi);
        let s = self.layout.separator;
        let line = IRect {
            x: s.x + inset,
            y: s.y + s.h / 2,
            w: s.w - 2 * inset,
            h: px(1, dpi).max(1),
        };
        win.set_quad(
            QUAD_SEP,
            solid(
                super::Z_MARK,
                line.shifted(origin),
                0.0,
                pal.separator,
                None,
            ),
        );

        // The header: the tip of the icon under the pointer, cut before the pin button.
        let h = self.layout.header;
        let room = (h.w - 2 * inset - pin_room(dpi)).max(1) as u32;
        let text_h = measure("0", &label).1;
        let ink = if lit.is_some() { pal.text } else { pal.dim };
        put_text(
            win,
            TEXT_TIP,
            &self.header_text(),
            label.with_max_width(room),
            [
                origin[0] + (h.x + inset) as f32,
                origin[1] + h.y as f32 + (h.h - text_h) as f32 / 2.0,
            ],
            ink,
        );
    }

    fn event(&mut self, event: Event) -> Reply {
        match event {
            Event::MouseMove { x, y } => {
                let to = self.icon_at(x, y);
                if to == self.hover {
                    return Reply::IDLE;
                }
                let timer = self.hover_to(to);
                Reply {
                    redraw: true,
                    close: false,
                    timer,
                }
            }
            Event::MouseDown { x, y, primary } => {
                let before = self.pressed;
                self.pressed = self.icon_at(x, y).map(|i| (i, primary));
                Reply {
                    redraw: self.pressed.is_some() || before.is_some(),
                    ..Reply::IDLE
                }
            }
            Event::MouseUp { x, y, primary } => {
                let pressed = self.pressed.take();
                match (pressed, self.icon_at(x, y)) {
                    // A click: the release is on the icon the press went down on, with the same button.
                    (Some((down, p)), Some(up))
                        if down == up && p == primary && up < self.icons.len() =>
                    {
                        self.click(up, primary)
                    }
                    // The pressed plate goes back to the hover one.
                    (Some(_), _) => Reply {
                        redraw: true,
                        ..Reply::IDLE
                    },
                    (None, _) => Reply::IDLE,
                }
            }
            Event::CaptureLost => {
                let was = self.pressed.take().is_some();
                Reply {
                    redraw: was,
                    ..Reply::IDLE
                }
            }
            Event::Timer => {
                // The pointer rested on a version 4 icon that draws its own tip: it may show it now.
                if let Some(i) = self.hover.filter(|i| *i < self.icons.len()) {
                    let v = &self.icons[i];
                    if wants_popup_events(v.version, v.show_tip) && self.popup_open.is_none() {
                        self.popup_open = Some(v.key.clone());
                        self.send(i, vec![NIN_POPUPOPEN]);
                    }
                }
                Reply {
                    timer: TimerRequest::Cancel,
                    ..Reply::IDLE
                }
            }
            Event::Key(vk) => self.key(vk),
            Event::Char(_) | Event::Wheel { .. } => Reply::IDLE,
        }
    }

    fn external_changed(&mut self) -> Reply {
        self.reread()
    }

    fn gives_foreground(&self) -> bool {
        // The click's app is about to open its menu: it takes the foreground, the host does not give it back.
        self.pending
            .as_ref()
            .is_some_and(Delivery::wants_foreground)
    }

    fn closed(&mut self, _: CloseReason) {
        // An app that drew its own pop-up on hover is told it may take it down.
        self.close_popup();
        // The popover is closed, the foreground was not restored: now the app is allowed to take it and is told.
        self.flush();
    }
}

impl Tray {
    fn key(&mut self, vk: u32) -> Reply {
        let n = self.icons.len();
        let walk = |s: &mut Self, step: Step| {
            let from = s.focus.or(s.hover);
            let to = match from {
                // The first walking key lands on the first icon, whichever way it points.
                None => 0,
                Some(f) => s.layout.step(f.min(n.saturating_sub(1)), step),
            };
            let changed = s.focus != Some(to);
            s.focus = Some(to);
            // A key takes the lit icon from the pointer: the focus is the one that shows.
            s.hover = None;
            Reply {
                redraw: changed,
                ..Reply::IDLE
            }
        };
        match vk {
            VK_ESCAPE => Reply {
                redraw: false,
                close: true,
                timer: TimerRequest::Cancel,
            },
            _ if n == 0 => Reply::IDLE,
            VK_TAB | VK_RIGHT => walk(self, Step::Next),
            VK_LEFT => walk(self, Step::Prev),
            VK_UP => walk(self, Step::Up),
            VK_DOWN => walk(self, Step::Down),
            VK_HOME => walk(self, Step::First),
            VK_END => walk(self, Step::Last),
            VK_RETURN | VK_SPACE => self.key_activate(Button::Left),
            VK_APPS => self.key_activate(Button::Right),
            _ => Reply::IDLE,
        }
    }
}

impl Pinnable for Tray {
    fn id(&self) -> &'static str {
        "tray"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }

    fn kept_open(&mut self) {
        // Pinned: the pick leaves the popover where it is, so there is no close to wait for.
        self.flush();
    }
}

#[cfg(test)]
mod tests;
