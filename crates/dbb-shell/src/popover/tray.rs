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
mod tests {
    use super::*;
    use crate::tray::model::Image;
    use dbb_win::text::TextStyle;
    use dbb_win::tray::table::{
        NIN_KEYSELECT, NIN_SELECT, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_RBUTTONDOWN, WM_RBUTTONUP,
    };
    use std::cell::{Cell, RefCell};
    use std::sync::Arc;

    thread_local! {
        static ICONS: RefCell<Vec<IconView>> = const { RefCell::new(Vec::new()) };
        static SENT: RefCell<Vec<Delivery>> = const { RefCell::new(Vec::new()) };
        static ENABLED: Cell<bool> = const { Cell::new(true) };
        static CLOCK: Cell<u32> = const { Cell::new(10_000) };
    }

    fn view(uid: u32, version: u32, show_tip: bool) -> IconView {
        IconView {
            key: IconKey::Id {
                hwnd: 0x100 + uid as isize,
                uid,
            },
            hwnd: 0x100 + uid as isize,
            uid,
            version,
            callback_msg: 0x0400 + uid,
            tip: format!("App {uid}\nsecond line"),
            show_tip,
            image: Some(Arc::new(Image::new(1, 1, vec![uid as u8, 0, 0, 255]))),
            pid: 4000 + uid,
        }
    }

    fn system(icons: Vec<IconView>) {
        ICONS.with(|i| *i.borrow_mut() = icons);
        SENT.with(|s| s.borrow_mut().clear());
        ENABLED.with(|e| e.set(true));
        CLOCK.with(|c| c.set(10_000));
    }

    fn sent() -> Vec<Delivery> {
        SENT.with(|s| std::mem::take(&mut *s.borrow_mut()))
    }

    fn hooks() -> Hooks {
        Hooks {
            read: || ICONS.with(|i| i.borrow().clone()),
            deliver: |d| SENT.with(|s| s.borrow_mut().push(d.clone())),
            enabled: || ENABLED.with(|e| e.get()),
            now_ms: || CLOCK.with(|c| c.get()),
            double_click_ms: || 500,
        }
    }

    /// Half an em per character, no GDI.
    fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
        (
            s.chars().count() as i32 * style.px as i32 / 2 + 4,
            style.px as i32 + 5,
        )
    }

    fn work() -> Rect {
        Rect {
            left: -1920,
            top: 37,
            right: 0,
            bottom: 1080 - 85,
        }
    }

    fn popover(icons: Vec<IconView>) -> Tray {
        system(icons);
        let anchor = Anchor::BelowCentred(Rect {
            left: -400,
            top: 5,
            right: -370,
            bottom: 32,
        });
        Tray::with(anchor, work(), 96, hooks(), fixed_measure)
    }

    fn at(t: &Tray, i: usize) -> (i32, i32) {
        t.anchor_of(i)
    }

    /// A click as the host sees it: the reply, and when it closes the popover, the close (which posts the callbacks).
    fn click(t: &mut Tray, i: usize, primary: bool) -> Reply {
        let (x, y) = at(t, i);
        t.event(Event::MouseDown { x, y, primary });
        let r = t.event(Event::MouseUp { x, y, primary });
        if r.close {
            t.closed(CloseReason::Content);
        }
        r
    }

    /// A key as the host sees it, like [`click`].
    fn key(t: &mut Tray, vk: u32) -> Reply {
        let r = t.event(Event::Key(vk));
        if r.close {
            t.closed(CloseReason::Content);
        }
        r
    }

    fn three() -> Vec<IconView> {
        vec![view(1, 0, false), view(2, 4, false), view(3, 4, true)]
    }

    #[test]
    fn the_grid_has_six_columns_up_to_eighteen_icons_then_eight() {
        assert_eq!(
            [
                columns(0),
                columns(1),
                columns(4),
                columns(6),
                columns(7),
                columns(18)
            ],
            [1, 1, 4, 6, 6, 6]
        );
        assert_eq!([columns(19), columns(30), columns(64)], [8, 8, 8]);
        let l = Layout::new(96, 20, 100);
        assert_eq!((l.cols, l.cells.len()), (8, 20));
        assert_eq!(
            l.cells[8].y,
            l.cells[0].y + CELL,
            "the ninth icon starts the second row"
        );
        assert_eq!(l.cells[8].x, l.cells[0].x);
    }

    #[test]
    fn the_layout_stacks_header_separator_and_rows_without_gaps_and_scales() {
        for count in [1usize, 5, 6, 7, 18, 19, 64] {
            let one = Layout::new(96, count, 100);
            let two = Layout::new(192, count, 200);
            assert_eq!(
                (two.w, two.h),
                (2 * one.w, 2 * one.h),
                "{count} icons scale with the dpi"
            );
            assert_eq!(one.header.y + one.header.h, one.separator.y);
            assert_eq!(one.separator.y + one.separator.h, one.cells[0].y);
            let rows = count.div_ceil(one.cols) as i32;
            assert_eq!(one.h, one.cells[0].y + rows * CELL + 6);
            assert!(one.w >= MIN_W);
            for c in &one.cells {
                assert!(
                    c.x >= 6 && c.x + c.w <= one.w - 6,
                    "{count}: {c:?} inside the glass"
                );
            }
            // The grid is centred under the header.
            let first = one.cells[0].x - 6;
            let last = one.w - 6 - (one.cells[one.cols - 1].x + CELL);
            assert!((first - last).abs() <= 1, "{count}: {first} / {last}");
        }
    }

    #[test]
    fn more_icons_than_the_cap_are_not_laid_out() {
        let l = Layout::new(96, MAX_SHOWN + 30, 100);
        assert_eq!(l.cells.len(), MAX_SHOWN);
    }

    #[test]
    fn a_point_finds_its_icon_and_the_gaps_find_none() {
        let l = Layout::new(96, 5, 100);
        for (i, c) in l.cells.iter().enumerate() {
            let [x, y] = c.centre();
            assert_eq!(l.icon_at(x as i32, y as i32), Some(i));
            assert_eq!(
                l.icon_at(c.x, c.y),
                Some(i),
                "the top-left corner is inside"
            );
            assert_eq!(
                l.icon_at(c.x + c.w, c.y),
                if i + 1 < 5 { Some(i + 1) } else { None },
                "the far edge is the next cell's"
            );
        }
        assert_eq!(l.icon_at(0, 0), None);
        assert_eq!(
            l.icon_at(l.header.x + 2, l.header.y + 2),
            None,
            "the header is no icon"
        );
        let [px, py] = l.pin.centre();
        assert_eq!(
            l.icon_at(px as i32, py as i32),
            None,
            "the pin button is not an icon"
        );
    }

    #[test]
    fn the_pin_button_ends_the_header_and_leaves_the_text_room() {
        for dpi in [96, 144, 192] {
            let l = Layout::new(dpi, 3, 140);
            assert_eq!(l.pin.x + l.pin.w, l.header.x + l.header.w, "flush right");
            assert_eq!(l.pin.w, px(super::super::PIN_BTN, dpi));
            assert!(l.pin.y >= l.header.y && l.pin.y + l.pin.h <= l.header.y + l.header.h);
            let text_x = l.header.x + px(style::ROW_PAD_X, dpi);
            assert!(
                text_x + 140 <= l.pin.x || l.w >= px(style::MAX_WIDTH, dpi) || dpi != 96,
                "the resting text fits before the pin"
            );
        }
        // A long resting text widens the popover, up to the menus' widest.
        assert!(Layout::new(96, 2, 300).w > MIN_W);
        assert_eq!(Layout::new(96, 2, 9000).w, style::MAX_WIDTH);
    }

    #[test]
    fn it_opens_centred_under_its_anchor_inside_the_work_area_of_its_monitor() {
        let mut t = popover(three());
        let plans = t.plan();
        assert_eq!((plans.len(), plans[0].glass), (1, t.glass));
        assert_eq!(
            (t.glass.width(), t.glass.height()),
            (t.layout.w, t.layout.h)
        );
        assert!(
            t.glass.left >= work().left && t.glass.right <= work().right,
            "on the monitor left of the primary: {:?}",
            t.glass
        );
        assert_eq!(t.glass.top, 32 + style::ANCHOR_GAP);
        assert_eq!(t.max_levels(), 1);
        assert_eq!(t.id(), "tray");
        // Centred on the chevron when there is room.
        let wide = Tray::with(
            Anchor::BelowCentred(Rect {
                left: -1000,
                top: 5,
                right: -970,
                bottom: 32,
            }),
            work(),
            96,
            hooks(),
            fixed_measure,
        );
        assert_eq!(wide.glass.left + wide.glass.right, -1000 + -970);
    }

    #[test]
    fn entering_an_icon_sends_one_mouse_move_with_the_screen_point_of_the_icon() {
        let mut t = popover(three());
        let (x, y) = at(&t, 0);
        let r = t.event(Event::MouseMove { x, y });
        assert!(r.redraw);
        assert_eq!(
            r.timer,
            TimerRequest::Cancel,
            "a version 0 icon has no pop-up"
        );
        let d = sent();
        assert_eq!(d.len(), 1);
        assert_eq!(
            (d[0].hwnd, d[0].pid, d[0].events.clone(), d[0].anchor),
            (0x101, 4001, vec![WM_MOUSEMOVE], (x, y))
        );
        assert!(
            x < 0,
            "a negative screen coordinate stays negative: the encoding handles it"
        );
        // The same icon again: nothing is sent.
        assert_eq!(t.event(Event::MouseMove { x: x + 1, y }), Reply::IDLE);
        assert!(sent().is_empty());
        assert_eq!(t.header_text(), "App 1 \u{b7} second line");
    }

    #[test]
    fn a_version_4_icon_that_draws_its_own_tip_gets_a_dwell_timer_then_popup_open_and_popup_close()
    {
        let mut t = popover(three());
        let (x, y) = at(&t, 1);
        let r = t.event(Event::MouseMove { x, y });
        assert_eq!(r.timer, TimerRequest::Arm(HOVER_DWELL_MS));
        assert_eq!(sent()[0].events, [WM_MOUSEMOVE]);
        t.event(Event::Timer);
        let d = sent();
        assert_eq!(
            (d.len(), d[0].events.clone(), d[0].version),
            (1, vec![NIN_POPUPOPEN], 4)
        );
        // The timer again does not send it twice.
        t.event(Event::Timer);
        assert!(sent().is_empty());
        // Leaving the icon takes the pop-up down.
        let off = t.event(Event::MouseMove {
            x: t.glass.left + 1,
            y: t.glass.top + 1,
        });
        assert_eq!(off.timer, TimerRequest::Cancel);
        let d = sent();
        assert_eq!(
            (d.len(), d[0].events.clone(), d[0].uid),
            (1, vec![NIN_POPUPCLOSE], 2)
        );
    }

    #[test]
    fn a_version_4_icon_with_the_standard_tooltip_or_an_older_one_never_gets_popup_events() {
        let mut t = popover(three());
        for i in [0usize, 2] {
            let (x, y) = at(&t, i);
            let r = t.event(Event::MouseMove { x, y });
            assert_eq!(r.timer, TimerRequest::Cancel, "icon {i}");
            t.event(Event::Timer);
        }
        let events: Vec<u32> = sent().into_iter().flat_map(|d| d.events).collect();
        assert_eq!(events, [WM_MOUSEMOVE, WM_MOUSEMOVE]);
    }

    #[test]
    fn closing_the_popover_takes_down_a_popup_that_is_open() {
        let mut t = popover(three());
        let (x, y) = at(&t, 1);
        t.event(Event::MouseMove { x, y });
        t.event(Event::Timer);
        sent();
        t.closed(CloseReason::Dismissed);
        assert_eq!(
            sent().iter().map(|d| d.events.clone()).collect::<Vec<_>>(),
            [vec![NIN_POPUPCLOSE]]
        );
        t.closed(CloseReason::Dismissed);
        assert!(sent().is_empty(), "once");
    }

    #[test]
    fn a_left_click_sends_the_version_s_events_and_closes_the_popover() {
        let mut t = popover(three());
        let r = click(&mut t, 0, true);
        assert!(r.close);
        let d = sent();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
        assert_eq!(
            d[0].messages(),
            [
                (0x401, 1, WM_LBUTTONDOWN as isize),
                (0x401, 1, WM_LBUTTONUP as isize)
            ]
        );
        let mut t = popover(three());
        click(&mut t, 1, true);
        // Version 4: the mouse messages (version 4 encoding), then the documented event.
        let d = sent();
        assert_eq!(d[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT]);
        let ids: Vec<(isize, isize)> = d[0]
            .messages()
            .iter()
            .map(|(_, _, lp)| (lp & 0xFFFF, (lp >> 16) & 0xFFFF))
            .collect();
        assert_eq!(
            ids,
            [
                (WM_LBUTTONDOWN as isize, 2),
                (WM_LBUTTONUP as isize, 2),
                (NIN_SELECT as isize, 2)
            ],
            "every event carries the id"
        );
    }

    #[test]
    fn a_right_click_sends_the_button_events_or_the_context_menu_event() {
        let mut t = popover(three());
        assert!(click(&mut t, 0, false).close);
        assert_eq!(sent()[0].events, [WM_RBUTTONDOWN, WM_RBUTTONUP]);
        let mut t = popover(three());
        click(&mut t, 2, false);
        let d = sent();
        assert_eq!(d[0].events, [WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU]);
        let (_, wp, lp) = d[0].messages()[2];
        assert_eq!(
            (lp & 0xFFFF, (lp >> 16) & 0xFFFF),
            (WM_CONTEXTMENU as isize, 3),
            "event and id"
        );
        assert_eq!(
            (wp & 0xFFFF) as u16 as i16 as i32,
            d[0].anchor.0,
            "the anchor is negative on this monitor and survives the packing"
        );
    }

    #[test]
    fn a_click_posts_from_the_close_after_the_host_was_told_not_to_give_the_foreground_back() {
        let mut t = popover(three());
        assert!(!t.gives_foreground(), "nothing was picked");
        let (x, y) = at(&t, 1);
        t.event(Event::MouseDown {
            x,
            y,
            primary: false,
        });
        let r = t.event(Event::MouseUp {
            x,
            y,
            primary: false,
        });
        // The pick asks the host to close and not to restore the foreground; nothing is posted yet.
        assert!(r.close);
        assert!(
            t.gives_foreground(),
            "the app opens its menu: the host must not hand the foreground back"
        );
        assert!(
            sent().is_empty(),
            "the callbacks wait for the close: grant and posts come after it"
        );
        t.closed(CloseReason::Content);
        let d = sent();
        assert_eq!(
            (d.len(), d[0].events.clone()),
            (1, vec![WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU])
        );
        assert!(
            d[0].wants_foreground() && d[0].pid == 4002,
            "so the delivery grants the app's process first"
        );
        assert!(!t.gives_foreground(), "once posted there is nothing left");
        // Closing again (or for another reason) posts nothing twice.
        t.closed(CloseReason::Dismissed);
        assert!(sent().is_empty());
        // A popover dismissed without a pick gives the foreground back as it always did.
        assert!(!popover(three()).gives_foreground());
    }

    #[test]
    fn a_second_left_click_on_the_same_icon_within_the_double_click_time_is_a_double_click() {
        let mut t = popover(three());
        click(&mut t, 0, true);
        assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
        CLOCK.with(|c| c.set(10_300));
        click(&mut t, 0, true);
        assert_eq!(sent()[0].events, [WM_LBUTTONDBLCLK, WM_LBUTTONUP]);
        // Too late, or another icon, or the other button: a single click.
        CLOCK.with(|c| c.set(10_300 + 600));
        click(&mut t, 0, true);
        assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
        CLOCK.with(|c| c.set(10_900 + 100));
        click(&mut t, 1, true);
        assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT]);
        // A version 4 icon gets the double click message too, and `NIN_SELECT` once per double click (the first click sent it).
        CLOCK.with(|c| c.set(11_000 + 100));
        click(&mut t, 1, true);
        assert_eq!(sent()[0].events, [WM_LBUTTONDBLCLK, WM_LBUTTONUP]);
        // The clock wrapping around is no double click.
        let mut w = popover(three());
        CLOCK.with(|c| c.set(u32::MAX - 100));
        click(&mut w, 0, true);
        sent();
        CLOCK.with(|c| c.set(50));
        click(&mut w, 0, true);
        assert_eq!(
            sent()[0].events,
            [WM_LBUTTONDBLCLK, WM_LBUTTONUP],
            "151 ms apart across the wrap"
        );
        let mut right = popover(three());
        click(&mut right, 0, true);
        sent();
        click(&mut right, 0, false);
        assert_eq!(sent()[0].events, [WM_RBUTTONDOWN, WM_RBUTTONUP]);
    }

    #[test]
    fn a_press_alone_a_release_elsewhere_or_with_another_button_is_not_a_click() {
        let mut t = popover(three());
        let (x, y) = at(&t, 0);
        assert!(
            t.event(Event::MouseDown {
                x,
                y,
                primary: true
            })
            .redraw
        );
        assert!(sent().is_empty(), "the click is the release");
        let (x1, y1) = at(&t, 1);
        let r = t.event(Event::MouseUp {
            x: x1,
            y: y1,
            primary: true,
        });
        assert!(
            !r.close && r.redraw,
            "released on another icon: the plate goes back"
        );
        t.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        assert!(
            !t.event(Event::MouseUp {
                x,
                y,
                primary: false
            })
            .close,
            "the other button's release"
        );
        assert!(
            !t.event(Event::MouseUp {
                x,
                y,
                primary: true
            })
            .close,
            "a release with no press"
        );
        assert!(sent().is_empty());
        t.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        assert!(t.event(Event::CaptureLost).redraw && t.pressed.is_none());
        assert!(!t.event(Event::CaptureLost).redraw);
    }

    #[test]
    fn the_keys_walk_the_grid_select_and_open_the_menu() {
        let mut t = popover(
            (1..=8)
                .map(|u| view(u, 0, false))
                .chain([view(9, 4, false)])
                .collect(),
        );
        assert_eq!(t.layout.cols, 6);
        assert!(
            !t.event(Event::Key(VK_RETURN)).close,
            "nothing has the focus"
        );
        assert!(t.event(Event::Key(VK_TAB)).redraw);
        assert_eq!(t.focus, Some(0));
        t.event(Event::Key(VK_RIGHT));
        t.event(Event::Key(VK_DOWN));
        assert_eq!(t.focus, Some(7), "down keeps the column: 1 + 6");
        t.event(Event::Key(VK_UP));
        assert_eq!(t.focus, Some(1));
        t.event(Event::Key(VK_UP));
        assert_eq!(t.focus, Some(1), "the top row has nothing above");
        t.event(Event::Key(VK_LEFT));
        t.event(Event::Key(VK_LEFT));
        assert_eq!(t.focus, Some(0));
        t.event(Event::Key(VK_END));
        assert_eq!(t.focus, Some(8));
        t.event(Event::Key(VK_DOWN));
        assert_eq!(t.focus, Some(8));
        t.event(Event::Key(VK_HOME));
        assert_eq!(t.focus, Some(0));
        // Enter selects: left click events for an old icon, NIN_KEYSELECT for a version 4 one.
        assert!(key(&mut t, VK_RETURN).close);
        assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
        t.event(Event::Key(VK_END));
        assert!(key(&mut t, VK_SPACE).close);
        assert_eq!(sent()[0].events, [NIN_KEYSELECT]);
        t.event(Event::Key(VK_HOME));
        assert!(key(&mut t, VK_APPS).close);
        assert_eq!(sent()[0].events, [WM_RBUTTONDOWN, WM_RBUTTONUP]);
        t.event(Event::Key(VK_END));
        key(&mut t, VK_APPS);
        assert_eq!(
            sent()[0].events,
            [WM_CONTEXTMENU],
            "a key is no mouse: no button messages for a version 4 icon"
        );
        assert!(t.event(Event::Key(VK_ESCAPE)).close);
        let other = t.event(Event::Key(0x41));
        assert!(!other.close && !other.redraw);
    }

    #[test]
    fn the_icon_under_the_pointer_or_focus_decides_the_header_text() {
        let mut t = popover(three());
        assert_eq!(t.header_text(), HEADER_HINT);
        t.event(Event::Key(VK_TAB));
        assert_eq!(t.header_text(), tip_line(&t.icons[0].tip));
        assert_eq!(tip_line("  Volume\r\n  Muted \n\n"), "Volume \u{b7} Muted");
        assert_eq!(tip_line(""), UNTITLED);
        assert_eq!(tip_line("   \n "), UNTITLED);
    }

    #[test]
    fn a_change_outside_is_read_the_size_follows_and_the_hover_follows_its_icon() {
        let mut t = popover(three());
        assert_eq!(t.external_changed(), Reply::IDLE, "nothing changed");
        let (x, y) = at(&t, 1);
        t.event(Event::MouseMove { x, y });
        sent();
        let size = (t.layout.w, t.layout.h);
        // The first icon went away: the hovered one is the first now.
        ICONS.with(|i| {
            i.borrow_mut().remove(0);
        });
        let r = t.external_changed();
        assert!(r.redraw && !r.close);
        assert_eq!((t.icons.len(), t.hover), (2, Some(0)));
        assert_eq!(
            (t.layout.w, t.layout.h),
            size,
            "two icons fit the same grid"
        );
        // Many more: the glass grows and is placed again.
        ICONS.with(|i| *i.borrow_mut() = (1..=20).map(|u| view(u, 0, false)).collect());
        assert!(t.external_changed().redraw);
        assert!(t.layout.h > size.1);
        assert_eq!(
            (t.glass.width(), t.glass.height()),
            (t.layout.w, t.layout.h)
        );
        assert_eq!(t.glass.top, 32 + style::ANCHOR_GAP);
        // A tip that changed redraws; the same list does not.
        ICONS.with(|i| i.borrow_mut()[0].tip = "new tip".into());
        assert!(t.external_changed().redraw);
        assert_eq!(t.external_changed(), Reply::IDLE);
    }

    #[test]
    fn the_popover_closes_when_the_last_icon_goes_or_the_host_is_turned_off() {
        let mut t = popover(three());
        ICONS.with(|i| i.borrow_mut().clear());
        assert!(t.external_changed().close);
        let mut t = popover(three());
        ENABLED.with(|e| e.set(false));
        assert!(t.external_changed().close, "top_bar.tray went off");
    }

    #[test]
    fn a_pinned_popover_stays_open_when_an_icon_is_clicked_and_the_app_is_still_told() {
        let t = popover(three());
        let pin_at = {
            let [x, y] = t.layout.pin.centre();
            (t.glass.left + x as i32, t.glass.top + y as i32)
        };
        let icon_at = at(&t, 0);
        let mut p = super::super::pin::Pin::new(t, false);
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
        assert!(sent().is_empty(), "the pin is not an icon");
        p.event(Event::MouseDown {
            x: icon_at.0,
            y: icon_at.1,
            primary: true,
        });
        let r = p.event(Event::MouseUp {
            x: icon_at.0,
            y: icon_at.1,
            primary: true,
        });
        assert!(!r.close, "pinned: a pick leaves the popover open");
        assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
        // The last icon going away still closes it.
        ICONS.with(|i| i.borrow_mut().clear());
        assert!(p.external_changed().close);
    }

    #[test]
    fn an_icon_without_a_picture_is_still_an_icon_and_a_dead_pointer_position_is_none() {
        let mut v = view(1, 0, false);
        v.image = None;
        let mut t = popover(vec![v]);
        assert_eq!(t.layout.cells.len(), 1);
        let (x, y) = at(&t, 0);
        t.event(Event::MouseMove { x, y });
        assert_eq!(sent().len(), 1);
        // The pointer leaving the popover altogether (the host reports a far point).
        let r = t.event(Event::MouseMove {
            x: -100_000,
            y: -100_000,
        });
        assert!(r.redraw && t.hover.is_none());
    }
}
