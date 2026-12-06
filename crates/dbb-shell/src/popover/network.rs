//! The network popover (docs/visual-design.md 4, M3): the current connection (name, kind, internet or not), the Wi-Fi
//! networks in range (strongest first, at most ten: a check on the connected one, a padlock on a secured one, the signal)
//! and a "Network settings…" row. A PC without a Wi-Fi adapter shows the connection and the settings row only.
//!
//! A click on a network that has a saved profile connects with it (`WlanConnect`, documented) and the popover stays
//! open: the "Wi-Fi" header says "Connecting…" and then, after a failure, "Couldn't connect" (on success the list shows
//! the new check). A network without a profile opens the Wi-Fi page of the Settings app (`ms-settings:network-wifi`),
//! where the user enters the key: this popover has no password field. The connected network does nothing. "Network
//! settings…" opens `ms-settings:network`.
//!
//! A press and the focus belong to a network (its SSID on its adapter), not to a row: a scan that finishes meanwhile
//! can re-sort the list, and a release on a row that now holds another network does nothing.
//!
//! The list is asked for when the popover opens (`dbb_win::network::scan`: the first read and a scan request) and dropped
//! when it closes (`scan_done`); nothing scans while the popover is closed. State changes arrive through
//! `external_changed`, which the app calls on every message of the network worker.
//!
//! Keys: Up and Down (or Tab) walk the networks that can be clicked and the settings row, Enter or Space presses the
//! one that has the focus, Escape closes. The boxes ([`Layout`]), the order of the controls and the answers to input are
//! pure and unit-tested; the state, the connect call, the scan calls and the opener of the settings pages are injected.

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::{
    backdrop::Rect,
    glyph::{self, Glyph},
    network::{self as sys, Attempt, State, WifiNetwork, MAX_NETWORKS},
    text::TextStyle,
};
use windows::core::GUID;

use super::{
    measure, pin::Pinnable, pin_box, pin_room, plan as plan_of, put_text, IRect, Measurer, VK_DOWN,
    VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB, VK_UP, Z_ICON, Z_PLATE,
};
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, px, Hc};
use crate::network::{detail, glyph_for, title, wifi_glyph};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};

/// What "Network settings…" opens, and what a network without a profile opens.
pub const NETWORK_SETTINGS: &str = "ms-settings:network";
pub const WIFI_SETTINGS: &str = "ms-settings:network-wifi";
const SETTINGS_LABEL: &str = "Network settings…";
const HEADER: &str = "Wi-Fi";
/// Replace the header while a connect runs or after it failed.
const CONNECTING: &str = "Connecting…";
const CONNECT_FAILED: &str = "Couldn't connect";
const SEARCHING: &str = "Searching for networks…";
const NONE_FOUND: &str = "No networks in range";

// Sizes at 100 % scale, in device pixels [U: taste]; the glass, its radius, its film, the row height and the text sizes
// are the menus'.
const MIN_W: i32 = 280;
const MAX_W: i32 = 380;
/// The block of the current connection: two lines of text beside the icon.
const CONN_H: i32 = 46;
const CONN_ICON: i32 = 22;
const CONN_GAP: i32 = 10;
/// The space between the lock and the signal icons.
const ICON_SPACE: i32 = 6;

/// What the user can press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// A network of the list (by index) that a click does something with: not the connected one.
    Network(usize),
    Settings,
}

/// The widths (device pixels) the layout needs from the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Widths {
    /// The wider of the two lines of the current connection.
    pub connection: i32,
    /// The widest network name (or placeholder text).
    pub network: i32,
    /// "Network settings…" and "Wi-Fi".
    pub action: i32,
}

/// Where everything is, in glass pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub connection: IRect,
    pub separators: Vec<IRect>,
    /// `Some` when the PC has a Wi-Fi adapter: the "Wi-Fi" header and the rows under it.
    pub header: Option<IRect>,
    /// One row per network (at least one in a Wi-Fi section: the placeholder), empty without a Wi-Fi section.
    pub rows: Vec<IRect>,
    pub settings: IRect,
    /// The pin button, at the right end of the connection block.
    pub pin: IRect,
}

impl Layout {
    /// `rows`: how many network rows (a Wi-Fi section has at least one); `wifi`: the PC has a Wi-Fi adapter.
    pub fn new(dpi: u32, widths: Widths, rows: usize, wifi: bool) -> Self {
        let (pad, inset) = (px(style::PAD, dpi), px(style::ROW_PAD_X, dpi));
        let icon = px(style::ICON, dpi);
        let conn_min = 2 * (pad + inset)
            + px(CONN_ICON, dpi)
            + px(CONN_GAP, dpi)
            + widths.connection
            + pin_room(dpi);
        let rows_min = 2 * (pad + inset)
            + icon
            + px(style::ICON_GAP, dpi)
            + widths.network
            + px(style::HINT_GAP, dpi)
            + 2 * icon
            + px(ICON_SPACE, dpi);
        let action_min = 2 * (pad + inset) + widths.action;
        let w = px(MIN_W, dpi)
            .max(conn_min)
            .max(rows_min)
            .max(action_min)
            .min(px(MAX_W, dpi).max(px(MIN_W, dpi)));

        let mut y = pad;
        let row = |y: i32, h: i32| IRect {
            x: pad,
            y,
            w: w - 2 * pad,
            h,
        };
        let mut next = |h: i32| {
            let r = row(y, h);
            y += h;
            r
        };
        let connection = next(px(CONN_H, dpi));
        let mut separators = vec![next(px(style::SEPARATOR_H, dpi))];
        let (header, rows) = if wifi {
            let header = next(px(style::HEADER_H, dpi));
            let rows: Vec<IRect> = (0..rows.max(1))
                .map(|_| next(px(style::ROW_H, dpi)))
                .collect();
            separators.push(next(px(style::SEPARATOR_H, dpi)));
            (Some(header), rows)
        } else {
            (None, Vec::new())
        };
        let settings = next(px(style::ROW_H, dpi));
        Self {
            w,
            h: y + pad,
            connection,
            separators,
            header,
            rows,
            settings,
            pin: pin_box(connection, dpi),
        }
    }

    /// The control at a point of the glass; `pressable` says which network rows a click does something with.
    pub fn target_at(&self, x: i32, y: i32, pressable: impl Fn(usize) -> bool) -> Option<Target> {
        if self.settings.contains(x, y) {
            return Some(Target::Settings);
        }
        self.rows
            .iter()
            .position(|r| r.contains(x, y))
            .filter(|i| pressable(*i))
            .map(Target::Network)
    }

    pub fn rect(&self, t: Target) -> IRect {
        match t {
            Target::Network(i) => self.rows[i],
            Target::Settings => self.settings,
        }
    }
}

/// Whether a click on `n` does something: the connected network is only shown.
fn pressable(n: &WifiNetwork) -> bool {
    !n.connected
}

/// Who a target is, independent of the row it is on: a scan can re-sort the list between a press and its release. A
/// network is its SSID on its adapter; the settings row has no key.
type Key = Option<(String, GUID)>;

fn key_of(networks: &[WifiNetwork], t: Target) -> Key {
    match t {
        Target::Network(i) => networks.get(i).map(|n| (n.ssid.clone(), n.interface)),
        Target::Settings => None,
    }
}

/// Where the network with `key` is now (a pressable one); `None` when it is gone.
fn find(networks: &[WifiNetwork], key: &(String, GUID)) -> Option<usize> {
    networks
        .iter()
        .position(|n| n.ssid == key.0 && n.interface == key.1 && pressable(n))
}

/// The text of the Wi-Fi header: the name of the section, or how the last connect went.
fn header_text(state: &State) -> &'static str {
    match state.attempt {
        Attempt::None => HEADER,
        Attempt::Connecting => CONNECTING,
        Attempt::Failed => CONNECT_FAILED,
    }
}

/// The controls in the order Tab and the arrows walk them: the pressable networks, then the settings row.
fn order(networks: &[WifiNetwork]) -> Vec<Target> {
    let mut all: Vec<Target> = networks
        .iter()
        .enumerate()
        .filter(|(_, n)| pressable(n))
        .map(|(i, _)| Target::Network(i))
        .collect();
    all.push(Target::Settings);
    all
}

/// Where the focus goes from `focus` by `step` (1 or -1) through `order`, round. Nothing focused: the first for a step
/// forward, the last for a step back.
fn step_focus(order: &[Target], focus: Option<Target>, step: i32) -> Option<Target> {
    if order.is_empty() {
        return None;
    }
    let len = order.len() as i32;
    let at = focus
        .and_then(|f| order.iter().position(|t| *t == f))
        .map(|i| i as i32);
    let next = match at {
        Some(i) => (i + step).rem_euclid(len),
        None if step > 0 => 0,
        None => len - 1,
    };
    Some(order[next as usize])
}

// Slots of the window's content model.
const QUAD_PLATE: usize = 0;
const QUAD_CONNECTION: usize = 1;
const QUAD_SEP: usize = 2; // and the next
const QUAD_CHECK: usize = 4; // MAX_NETWORKS slots
const QUAD_LOCK: usize = QUAD_CHECK + MAX_NETWORKS;
const QUAD_SIGNAL: usize = QUAD_LOCK + MAX_NETWORKS;
const IMAGE_CONNECTION: usize = 0;
const IMAGE_CHECK: usize = 1;
const IMAGE_LOCK: usize = 2;
const IMAGE_SIGNAL: usize = 3; // MAX_NETWORKS slots
const TEXT_TITLE: usize = 0;
const TEXT_DETAIL: usize = 1;
const TEXT_HEADER: usize = 2;
const TEXT_SETTINGS: usize = 3;
const TEXT_ROW: usize = 4; // MAX_NETWORKS slots

/// What the popover reads and does outside itself.
#[derive(Clone, Copy)]
struct Hooks {
    read: fn() -> State,
    /// `false`: the request was not taken (the service does not run).
    connect: fn(&WifiNetwork) -> bool,
    open_settings: fn(&'static str),
    /// The popover is on screen: read the list, scan.
    scan: fn(),
    /// The popover is gone.
    scan_done: fn(),
}

pub struct Network {
    state: State,
    layout: Layout,
    anchor: Anchor,
    work: Rect,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    hover: Option<Target>,
    focus: Option<Target>,
    /// The target a press went down on, and who it was (a click needs the release on the same one).
    pressed: Option<(Target, Key)>,
    /// The glyph and size each image slot holds (the connection, the lock; the signal icons are per row).
    uploaded_connection: Option<(Glyph, u32)>,
    uploaded_signal: [Option<(Glyph, u32)>; MAX_NETWORKS],
    check_lock_uploaded: bool,
    hooks: Hooks,
    measure: Measurer,
}

impl Network {
    /// The popover under `anchor` on the monitor with work area `work`, showing the system's state now.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        let hooks = Hooks {
            read: sys::state,
            connect: sys::connect,
            open_settings: crate::actions::open_target,
            scan: sys::scan,
            scan_done: sys::scan_done,
        };
        Self::with(anchor, work, dpi, hooks, measure)
    }

    fn with(anchor: Anchor, work: Rect, dpi: u32, hooks: Hooks, measure: Measurer) -> Self {
        let state = capped((hooks.read)());
        let layout = layout_of(&state, dpi, measure);
        let glass = place::place(
            anchor,
            (layout.w, layout.h),
            work,
            px(style::ANCHOR_GAP, dpi),
        );
        Self {
            state,
            layout,
            anchor,
            work,
            glass,
            dpi,
            hc: style::system_hc(),
            hover: None,
            focus: None,
            pressed: None,
            uploaded_connection: None,
            uploaded_signal: [None; MAX_NETWORKS],
            check_lock_uploaded: false,
            hooks,
            measure,
        }
    }

    fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        let networks = &self.state.networks;
        self.layout
            .target_at(x - self.glass.left, y - self.glass.top, |i| {
                networks.get(i).is_some_and(pressable)
            })
    }

    /// The text of the placeholder row, when the Wi-Fi section has no network to list.
    fn placeholder(&self) -> Option<&'static str> {
        if !self.state.wifi_adapter || !self.state.networks.is_empty() {
            return None;
        }
        Some(if self.state.listed {
            NONE_FOUND
        } else {
            SEARCHING
        })
    }

    /// Presses `t`. A known network connects and the popover stays open (the header shows how it goes; it closes when
    /// the request was not taken); an unknown one opens the page of the Settings app where its key is entered, and the
    /// settings row opens the network page: the popover closes.
    fn activate(&mut self, t: Target) -> Reply {
        match t {
            Target::Network(i) => match self.state.networks.get(i) {
                Some(n) if n.connected => return Reply::IDLE,
                Some(n) if n.profile.is_some() => {
                    let taken = (self.hooks.connect)(n);
                    return Reply {
                        redraw: false,
                        close: !taken,
                        timer: TimerRequest::Keep,
                    };
                }
                Some(_) => (self.hooks.open_settings)(WIFI_SETTINGS),
                None => return Reply::IDLE,
            },
            Target::Settings => (self.hooks.open_settings)(NETWORK_SETTINGS),
        }
        Reply {
            redraw: false,
            close: true,
            timer: TimerRequest::Keep,
        }
    }

    /// Reads the system again. The size follows the text and the number of rows.
    fn reread(&mut self) -> Reply {
        let new = capped((self.hooks.read)());
        if !new.available {
            // The system's network service went away: nothing left to show.
            return Reply {
                redraw: false,
                close: true,
                timer: TimerRequest::Keep,
            };
        }
        if new == self.state {
            return Reply::IDLE;
        }
        // Who has the focus now, before the rows change: the list may be re-sorted.
        let focus_key = self.focus.and_then(|f| key_of(&self.state.networks, f));
        self.state = new;
        let layout = layout_of(&self.state, self.dpi, self.measure);
        if layout != self.layout {
            self.layout = layout;
            self.glass = place::place(
                self.anchor,
                (self.layout.w, self.layout.h),
                self.work,
                px(style::ANCHOR_GAP, self.dpi),
            );
            self.hover = None;
            self.pressed = None;
        }
        // A press belongs to its network: when that one is gone, the press is too (a changed row is caught on release).
        if let Some((Target::Network(_), Some(key))) = &self.pressed {
            if find(&self.state.networks, key).is_none() {
                self.pressed = None;
            }
        }
        // The focus follows its network to its new row; one that is gone loses it.
        if let (Some(Target::Network(_)), Some(key)) = (self.focus, focus_key) {
            self.focus = find(&self.state.networks, &key).map(Target::Network);
        } else if let Some(Target::Network(i)) = self.focus {
            if !self.state.networks.get(i).is_some_and(pressable) {
                self.focus = None;
            }
        }
        Reply {
            redraw: true,
            close: false,
            timer: TimerRequest::Keep,
        }
    }

    /// Uploads the images the state needs (only what changed).
    fn set_glyphs(&mut self, win: &mut GlassWindow) {
        let mut put = |slot: usize, g: Glyph, size: u32, held: &mut Option<(Glyph, u32)>| {
            if *held == Some((g, size)) {
                return;
            }
            if let Some(img) = glyph::rasterize(g, size) {
                match win.set_image(slot, &img.rgba, size, size, Alpha::Straight) {
                    Ok(()) => *held = Some((g, size)),
                    Err(e) => log::warn!("network popover: glyph {g:?}: {e}"),
                }
            }
        };
        let (icon, conn) = (
            px(style::ICON, self.dpi).max(1) as u32,
            px(CONN_ICON, self.dpi).max(1) as u32,
        );
        if let Some(g) = glyph_for(&self.state) {
            put(IMAGE_CONNECTION, g, conn, &mut self.uploaded_connection);
        }
        for (i, n) in self.state.networks.iter().enumerate() {
            put(
                IMAGE_SIGNAL + i,
                wifi_glyph(sys::bars(n.quality)),
                icon,
                &mut self.uploaded_signal[i],
            );
        }
        if !self.check_lock_uploaded {
            let mut ok = true;
            for (slot, g) in [(IMAGE_CHECK, Glyph::Check), (IMAGE_LOCK, Glyph::Lock)] {
                match glyph::rasterize(g, icon) {
                    Some(img) => {
                        ok &= win
                            .set_image(slot, &img.rgba, icon, icon, Alpha::Straight)
                            .is_ok()
                    }
                    None => ok = false,
                }
            }
            self.check_lock_uploaded = ok;
        }
    }
}

/// Only the first [`MAX_NETWORKS`] networks are shown (the service gives no more).
fn capped(mut state: State) -> State {
    state.networks.truncate(MAX_NETWORKS);
    state
}

/// The text styles of the popover: the rows' label, the small dim line, the section header.
fn styles(dpi: u32) -> (TextStyle, TextStyle, TextStyle) {
    let s = style::styles(dpi);
    (s.label, s.hint, s.header)
}

fn layout_of(state: &State, dpi: u32, measure: Measurer) -> Layout {
    let (label, hint, header) = styles(dpi);
    let placeholder = [SEARCHING, NONE_FOUND]
        .iter()
        .map(|t| measure(t, &label).0)
        .max()
        .unwrap_or(0);
    let widths = Widths {
        connection: measure(&title(state), &label)
            .0
            .max(measure(&detail(state), &hint).0),
        network: state
            .networks
            .iter()
            .map(|n| measure(&n.ssid, &label).0)
            .chain(
                state
                    .wifi_adapter
                    .then_some(placeholder.min(px(MIN_W, dpi))),
            )
            .max()
            .unwrap_or(0),
        // The header's three texts: the width does not jump when a connect starts or fails.
        action: [HEADER, CONNECTING, CONNECT_FAILED]
            .iter()
            .map(|t| measure(t, &header).0)
            .fold(measure(SETTINGS_LABEL, &label).0, i32::max),
    };
    Layout::new(dpi, widths, state.networks.len(), state.wifi_adapter)
}

impl Content for Network {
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
        self.set_glyphs(win);
        let l = &self.layout;
        let measure = self.measure;
        let (label, hint, header) = styles(dpi);
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let solid =
            |z: i32, rect: RectF, radius: f32, fill: [f32; 4], image: Option<usize>| QuadSpec {
                z,
                rect,
                radius,
                fill: Fill::Solid(fill),
                image,
                opacity: 1.0,
            };

        // The plate under the hovered (or, without a hover, focused) control, stronger while the button is down on it.
        let plated = self.hover.or(self.focus);
        match plated {
            Some(t) => {
                let down = self.pressed.as_ref().is_some_and(|(p, _)| *p == t);
                win.set_quad(
                    QUAD_PLATE,
                    solid(
                        Z_PLATE,
                        l.rect(t).shifted(origin),
                        px(style::ROW_RADIUS, dpi) as f32,
                        pal.plate_of(down),
                        None,
                    ),
                );
            }
            None => win.clear_quad(QUAD_PLATE),
        }

        // The current connection: its icon, the name, the kind and the reach.
        let room = (l.w - 2 * (px(style::PAD, dpi) + px(style::ROW_PAD_X, dpi))).max(1) as u32;
        let c = l.connection;
        let icon = px(CONN_ICON, dpi) as f32;
        match glyph_for(&self.state) {
            Some(_) => {
                let rect = RectF {
                    x: origin[0] + c.x as f32 + inset,
                    y: origin[1] + c.y as f32 + (c.h as f32 - icon) / 2.0,
                    w: icon,
                    h: icon,
                };
                win.set_quad(
                    QUAD_CONNECTION,
                    solid(Z_ICON, rect, 0.0, pal.text, Some(IMAGE_CONNECTION)),
                );
            }
            None => win.clear_quad(QUAD_CONNECTION),
        }
        let text_x = c.x as f32 + inset + icon + px(CONN_GAP, dpi) as f32;
        let text_room =
            (room as f32 - icon - px(CONN_GAP, dpi) as f32 - pin_room(dpi) as f32).max(1.0) as u32;
        let (label_h, hint_h) = (measure("0", &label).1, measure("0", &hint).1);
        let block = (label_h + hint_h) as f32;
        let top = c.y as f32 + (c.h as f32 - block) / 2.0;
        put_text(
            win,
            TEXT_TITLE,
            &title(&self.state),
            label.with_max_width(text_room),
            [origin[0] + text_x, origin[1] + top],
            pal.text,
        );
        put_text(
            win,
            TEXT_DETAIL,
            &detail(&self.state),
            hint.with_max_width(text_room),
            [origin[0] + text_x, origin[1] + top + label_h as f32],
            pal.dim,
        );

        // The separators.
        for (i, sep) in l.separators.iter().enumerate() {
            let line = IRect {
                x: sep.x + inset as i32,
                y: sep.y + sep.h / 2,
                w: sep.w - 2 * inset as i32,
                h: px(1, dpi).max(1),
            };
            win.set_quad(
                QUAD_SEP + i,
                solid(
                    super::Z_MARK,
                    line.shifted(origin),
                    0.0,
                    pal.separator,
                    None,
                ),
            );
        }
        for i in l.separators.len()..2 {
            win.clear_quad(QUAD_SEP + i);
        }

        // The Wi-Fi section.
        let at = |r: IRect, h: i32, dx: f32| {
            [
                origin[0] + r.x as f32 + inset + dx,
                origin[1] + r.y as f32 + (r.h - h) as f32 / 2.0,
            ]
        };
        match l.header {
            Some(h) => put_text(
                win,
                TEXT_HEADER,
                header_text(&self.state),
                header,
                at(h, measure("0", &header).1, 0.0),
                pal.dim,
            ),
            None => put_text(win, TEXT_HEADER, "", header, [0.0; 2], pal.dim),
        }
        let side = px(style::ICON, dpi) as f32;
        let lead = (px(style::ICON, dpi) + px(style::ICON_GAP, dpi)) as f32;
        let placeholder = self.placeholder();
        for i in 0..MAX_NETWORKS {
            let (text_slot, check, lock, signal) =
                (TEXT_ROW + i, QUAD_CHECK + i, QUAD_LOCK + i, QUAD_SIGNAL + i);
            let (Some(row), Some(n)) = (l.rows.get(i), self.state.networks.get(i)) else {
                win.clear_quad(check);
                win.clear_quad(lock);
                win.clear_quad(signal);
                match (i, l.rows.first(), placeholder) {
                    (0, Some(row), Some(text)) => put_text(
                        win,
                        text_slot,
                        text,
                        label.with_max_width(room),
                        at(*row, measure("0", &label).1, 0.0),
                        pal.dim,
                    ),
                    _ => put_text(win, text_slot, "", label, [0.0; 2], pal.dim),
                }
                continue;
            };
            // The signal icon at the right edge, the padlock left of it, the name between the check column and them.
            let right = origin[0] + (row.x + row.w) as f32 - inset - side;
            let icon_y = origin[1] + row.y as f32 + (row.h as f32 - side) / 2.0;
            let ink = if n.connected { pal.text } else { pal.dim };
            win.set_quad(
                signal,
                solid(
                    Z_ICON,
                    RectF {
                        x: right,
                        y: icon_y,
                        w: side,
                        h: side,
                    },
                    0.0,
                    ink,
                    Some(IMAGE_SIGNAL + i),
                ),
            );
            let mut name_right = right;
            if n.secured {
                let x = right - side - px(ICON_SPACE, dpi) as f32;
                win.set_quad(
                    lock,
                    solid(
                        Z_ICON,
                        RectF {
                            x,
                            y: icon_y,
                            w: side,
                            h: side,
                        },
                        0.0,
                        pal.dim,
                        Some(IMAGE_LOCK),
                    ),
                );
                name_right = x;
            } else {
                win.clear_quad(lock);
            }
            if n.connected {
                let rect = RectF {
                    x: origin[0] + row.x as f32 + inset,
                    y: icon_y,
                    w: side,
                    h: side,
                };
                win.set_quad(check, solid(Z_ICON, rect, 0.0, pal.text, Some(IMAGE_CHECK)));
            } else {
                win.clear_quad(check);
            }
            let name_x = origin[0] + row.x as f32 + inset + lead;
            let name_room =
                (name_right - px(style::HINT_GAP, dpi) as f32 / 2.0 - name_x).max(1.0) as u32;
            let ink = if plated == Some(Target::Network(i)) {
                pal.plate_text
            } else {
                pal.text
            };
            put_text(
                win,
                text_slot,
                &n.ssid,
                label.with_max_width(name_room),
                [name_x, at(*row, measure("0", &label).1, 0.0)[1]],
                ink,
            );
        }

        // The settings row.
        let ink = if plated == Some(Target::Settings) {
            pal.plate_text
        } else {
            pal.text
        };
        put_text(
            win,
            TEXT_SETTINGS,
            SETTINGS_LABEL,
            label.with_max_width(room),
            at(l.settings, measure("0", &label).1, 0.0),
            ink,
        );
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
                self.pressed = self
                    .target_at(x, y)
                    .filter(|_| primary)
                    .map(|t| (t, key_of(&self.state.networks, t)));
                // The plate takes its pressed colour (or goes back to the hover one: another button went down).
                changed |= self.pressed.is_some() || before;
            }
            Event::MouseUp { x, y, primary } => {
                if let Some((pressed, key)) = self.pressed.take() {
                    // The pressed plate goes back to the hover one, whatever the button.
                    changed = true;
                    // The same row and the same network: a re-sort between the press and the release cancels the click.
                    let up = self.target_at(x, y);
                    if primary
                        && up == Some(pressed)
                        && up.and_then(|t| key_of(&self.state.networks, t)) == key
                    {
                        let reply = self.activate(pressed);
                        return Reply {
                            redraw: true,
                            ..reply
                        };
                    }
                }
            }
            Event::CaptureLost => changed |= self.pressed.take().is_some(),
            Event::Key(vk) => match vk {
                VK_ESCAPE => {
                    return Reply {
                        redraw: false,
                        close: true,
                        timer: TimerRequest::Keep,
                    }
                }
                VK_TAB | VK_DOWN | VK_UP => {
                    let step = if vk == VK_UP { -1 } else { 1 };
                    let next = step_focus(&order(&self.state.networks), self.focus, step);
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
            Event::Char(_) | Event::Timer | Event::Wheel { .. } => {}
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
        (self.hooks.scan)();
        TimerRequest::Keep
    }

    fn closed(&mut self, _: CloseReason) {
        (self.hooks.scan_done)();
    }
}

impl Pinnable for Network {
    fn id(&self) -> &'static str {
        "network"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbb_win::network::{Connectivity, Kind};
    use std::cell::RefCell;
    use windows::core::GUID;

    thread_local! {
        static SYSTEM: RefCell<State> = RefCell::new(State::default());
        static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn net(ssid: &str, quality: u32, secured: bool, connected: bool, known: bool) -> WifiNetwork {
        WifiNetwork {
            ssid: ssid.into(),
            quality,
            secured,
            connected,
            profile: known.then(|| format!("{ssid}-profile")),
            interface: GUID::zeroed(),
        }
    }

    fn system(state: State) {
        SYSTEM.with(|s| *s.borrow_mut() = state);
        LOG.with(|l| l.borrow_mut().clear());
    }

    fn wifi_state(networks: Vec<WifiNetwork>) -> State {
        State {
            available: true,
            connectivity: Connectivity::Internet,
            kind: Some(Kind::WiFi),
            name: "Home".into(),
            wifi_adapter: true,
            bars: 3,
            listed: true,
            networks,
            attempt: Attempt::None,
        }
    }

    fn three() -> Vec<WifiNetwork> {
        vec![
            net("Home", 90, true, true, true),
            net("Cafe", 60, true, false, true),
            net("Open", 30, false, false, false),
        ]
    }

    fn calls() -> Vec<String> {
        LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
    }

    fn read() -> State {
        SYSTEM.with(|s| s.borrow().clone())
    }

    fn connect(n: &WifiNetwork) -> bool {
        LOG.with(|l| {
            l.borrow_mut()
                .push(format!("connect {}", n.profile.clone().unwrap_or_default()))
        });
        true
    }

    fn connect_refused(_: &WifiNetwork) -> bool {
        false
    }

    fn open_settings(page: &'static str) {
        LOG.with(|l| l.borrow_mut().push(format!("open {page}")));
    }

    fn scan() {
        LOG.with(|l| l.borrow_mut().push("scan".into()));
    }

    fn scan_done() {
        LOG.with(|l| l.borrow_mut().push("scan_done".into()));
    }

    /// Half an em per character: no GDI (measuring on parallel test threads is not stable).
    fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
        (
            s.chars().count() as i32 * style.px as i32 / 2 + 4,
            style.px as i32 + 5,
        )
    }

    fn work() -> Rect {
        Rect {
            left: 0,
            top: 37,
            right: 1920,
            bottom: 1080 - 85,
        }
    }

    fn popover(state: State) -> Network {
        system(state);
        let anchor = Anchor::Below(Rect {
            left: 1660,
            top: 5,
            right: 1692,
            bottom: 32,
        });
        Network::with(
            anchor,
            work(),
            96,
            Hooks {
                read,
                connect,
                open_settings,
                scan,
                scan_done,
            },
            fixed_measure,
        )
    }

    fn screen(v: &Network, r: IRect) -> (i32, i32) {
        let [x, y] = r.centre();
        (v.glass.left + x as i32, v.glass.top + y as i32)
    }

    fn click(v: &mut Network, r: IRect) -> Reply {
        let (x, y) = screen(v, r);
        v.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        v.event(Event::MouseUp {
            x,
            y,
            primary: true,
        })
    }

    #[test]
    fn the_layout_stacks_connection_header_rows_and_settings() {
        let l = Layout::new(
            96,
            Widths {
                connection: 100,
                network: 100,
                action: 90,
            },
            3,
            true,
        );
        assert_eq!(l.w, MIN_W);
        assert_eq!(l.connection.y, 6);
        let header = l.header.unwrap();
        let mut stack = vec![l.connection, l.separators[0], header];
        stack.extend(l.rows.iter().copied());
        stack.extend([l.separators[1], l.settings]);
        for pair in stack.windows(2) {
            assert_eq!(pair[0].y + pair[0].h, pair[1].y, "no gap, no overlap");
        }
        assert!(stack.iter().all(|r| r.x == 6 && r.w == l.w - 12));
        assert_eq!((l.rows.len(), l.separators.len()), (3, 2));
        assert_eq!(l.h, l.settings.y + l.settings.h + 6);
        assert_eq!(l.connection.h, CONN_H);
    }

    #[test]
    fn without_a_wifi_adapter_there_is_no_wifi_section() {
        let l = Layout::new(
            96,
            Widths {
                connection: 100,
                network: 100,
                action: 90,
            },
            5,
            false,
        );
        assert!(l.header.is_none() && l.rows.is_empty());
        assert_eq!(l.separators.len(), 1);
        assert_eq!(l.settings.y, l.separators[0].y + l.separators[0].h);
        let with = Layout::new(96, Widths::default(), 0, true);
        assert_eq!(
            with.rows.len(),
            1,
            "a Wi-Fi section always has a row: the placeholder"
        );
        assert!(with.h > l.h);
    }

    #[test]
    fn a_long_name_widens_the_popover_up_to_the_maximum() {
        let wide = Layout::new(
            96,
            Widths {
                connection: 100,
                network: 220,
                action: 90,
            },
            1,
            true,
        );
        assert!(wide.w > MIN_W && wide.w < MAX_W, "{}", wide.w);
        let huge = Layout::new(
            96,
            Widths {
                connection: 5000,
                network: 5000,
                action: 90,
            },
            1,
            true,
        );
        assert_eq!(huge.w, MAX_W);
        assert_eq!(
            Layout::new(
                192,
                Widths {
                    connection: 10_000,
                    network: 10_000,
                    action: 180
                },
                1,
                true
            )
            .w,
            2 * MAX_W
        );
    }

    #[test]
    fn the_scale_grows_every_size() {
        let one = Layout::new(
            96,
            Widths {
                connection: 100,
                network: 100,
                action: 90,
            },
            2,
            true,
        );
        let two = Layout::new(
            192,
            Widths {
                connection: 200,
                network: 200,
                action: 180,
            },
            2,
            true,
        );
        assert_eq!((two.w, two.h), (2 * one.w, 2 * one.h));
    }

    #[test]
    fn a_point_finds_its_control_and_the_connected_row_is_none() {
        let l = Layout::new(
            96,
            Widths {
                connection: 100,
                network: 100,
                action: 90,
            },
            3,
            true,
        );
        let c = |r: IRect| (r.centre()[0] as i32, r.centre()[1] as i32);
        let all = |_: usize| true;
        let (x, y) = c(l.settings);
        assert_eq!(l.target_at(x, y, all), Some(Target::Settings));
        let (x, y) = c(l.rows[1]);
        assert_eq!(l.target_at(x, y, all), Some(Target::Network(1)));
        assert_eq!(l.target_at(x, y, |i| i != 1), None, "not pressable");
        let (x, y) = c(l.connection);
        assert_eq!(l.target_at(x, y, all), None);
        assert_eq!(l.target_at(0, 0, all), None);
    }

    #[test]
    fn the_pin_button_ends_the_connection_block_and_leaves_its_text_room() {
        for (dpi, connection, wifi) in [
            (96, 100, true),
            (96, 5000, true),
            (144, 120, false),
            (192, 100, true),
        ] {
            let l = Layout::new(
                dpi,
                Widths {
                    connection,
                    network: 100,
                    action: 90,
                },
                3,
                wifi,
            );
            let pin = l.pin;
            assert_eq!(
                (pin.x + pin.w, pin.w),
                (
                    l.connection.x + l.connection.w,
                    px(super::super::PIN_BTN, dpi)
                ),
                "flush right"
            );
            assert!(pin.y >= l.connection.y && pin.y + pin.h <= l.connection.y + l.connection.h);
            let text_x =
                l.connection.x + px(style::ROW_PAD_X, dpi) + px(CONN_ICON, dpi) + px(CONN_GAP, dpi);
            if l.w < px(MAX_W, dpi) {
                assert!(
                    text_x + connection <= pin.x,
                    "{text_x} + {connection} reaches {pin:?}"
                );
            }
            // No network row or the settings row answers on the button.
            let [x, y] = pin.centre();
            assert_eq!(l.target_at(x as i32, y as i32, |_| true), None);
        }
    }

    #[test]
    fn a_click_on_the_pin_pins_and_a_pinned_popover_still_connects_and_follows_the_list() {
        let v = popover(wifi_state(three()));
        let (pin_at, cafe_at) = (screen(&v, v.layout.pin), screen(&v, v.layout.rows[1]));
        let mut p = super::super::pin::Pin::new(v, false);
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
        assert!(calls().is_empty(), "the pin connects to nothing");
        p.event(Event::MouseDown {
            x: cafe_at.0,
            y: cafe_at.1,
            primary: true,
        });
        assert!(
            !p.event(Event::MouseUp {
                x: cafe_at.0,
                y: cafe_at.1,
                primary: true
            })
            .close
        );
        assert_eq!(calls(), ["connect Cafe-profile"]);
        // The list changing while it is pinned redraws it; the service going away closes it.
        system(wifi_state(vec![net("Home", 90, true, true, true)]));
        assert!(p.external_changed().redraw);
        system(State::default());
        assert!(p.external_changed().close);
    }

    #[test]
    fn the_tab_order_is_the_pressable_networks_then_settings_round() {
        let networks = three();
        let order = order(&networks);
        assert_eq!(
            order,
            [Target::Network(1), Target::Network(2), Target::Settings],
            "the connected network is skipped"
        );
        assert_eq!(step_focus(&order, None, 1), Some(Target::Network(1)));
        assert_eq!(step_focus(&order, None, -1), Some(Target::Settings));
        assert_eq!(
            step_focus(&order, Some(Target::Settings), 1),
            Some(Target::Network(1)),
            "round"
        );
        assert_eq!(
            step_focus(&order, Some(Target::Network(1)), -1),
            Some(Target::Settings),
            "round"
        );
        assert_eq!(
            step_focus(&order, Some(Target::Network(2)), 1),
            Some(Target::Settings)
        );
        assert_eq!(step_focus(&[], None, 1), None);
        // A focus that is not in the order starts again.
        assert_eq!(
            step_focus(&order, Some(Target::Network(0)), 1),
            Some(Target::Network(1))
        );
    }

    #[test]
    fn it_opens_under_its_anchor_and_shows_the_state() {
        let mut v = popover(wifi_state(three()));
        assert_eq!(v.max_levels(), 1);
        let plans = v.plan();
        assert_eq!((plans.len(), plans[0].glass), (1, v.glass));
        assert_eq!(
            (v.glass.width(), v.glass.height()),
            (v.layout.w, v.layout.h)
        );
        assert!(
            v.glass.right <= work().right,
            "pulled in from the right edge: {:?}",
            v.glass
        );
        assert_eq!(v.glass.top, 32 + style::ANCHOR_GAP);
        assert_eq!(v.layout.rows.len(), 3);
    }

    #[test]
    fn opening_asks_for_the_scan_and_closing_ends_it() {
        let mut v = popover(wifi_state(three()));
        assert!(
            calls().is_empty(),
            "creating the popover scans nothing: only the one that is shown does"
        );
        assert_eq!(v.opened(), TimerRequest::Keep);
        assert_eq!(calls(), ["scan"]);
        v.closed(CloseReason::Dismissed);
        assert_eq!(calls(), ["scan_done"]);
    }

    #[test]
    fn a_click_on_a_known_network_connects_and_stays_open() {
        let mut v = popover(wifi_state(three()));
        let row = v.layout.rows[1];
        let r = click(&mut v, row);
        assert!(!r.close, "the popover shows how the connect goes");
        assert_eq!(calls(), ["connect Cafe-profile"]);
    }

    #[test]
    fn a_connect_the_service_did_not_take_closes_and_does_nothing_more() {
        let mut v = popover(wifi_state(three()));
        v.hooks.connect = connect_refused;
        let row = v.layout.rows[1];
        assert!(click(&mut v, row).close);
    }

    #[test]
    fn the_header_says_how_the_connect_goes_and_keeps_its_width() {
        let mut s = wifi_state(three());
        assert_eq!(header_text(&s), HEADER);
        s.attempt = Attempt::Connecting;
        assert_eq!(header_text(&s), CONNECTING);
        s.attempt = Attempt::Failed;
        assert_eq!(header_text(&s), CONNECT_FAILED);
        // The popover follows the state through `external_changed` and does not resize for the longer text.
        let mut v = popover(wifi_state(three()));
        let (w, h) = (v.layout.w, v.layout.h);
        system(s);
        assert!(v.external_changed().redraw);
        assert_eq!((v.layout.w, v.layout.h), (w, h));
        assert_eq!(header_text(&v.state), CONNECT_FAILED);
    }

    /// `Cafe` and `Open` change places (a scan finished between the press and the release).
    fn swapped() -> Vec<WifiNetwork> {
        vec![
            net("Home", 90, true, true, true),
            net("Open", 70, false, false, false),
            net("Cafe", 60, true, false, true),
        ]
    }

    #[test]
    fn a_re_sort_between_press_and_release_never_connects_another_network() {
        let mut v = popover(wifi_state(three()));
        let down = screen(&v, v.layout.rows[1]);
        v.event(Event::MouseDown {
            x: down.0,
            y: down.1,
            primary: true,
        });
        system(wifi_state(swapped()));
        v.external_changed();
        // Row 1 now holds "Open": releasing there is another network.
        let r = v.event(Event::MouseUp {
            x: down.0,
            y: down.1,
            primary: true,
        });
        assert!(!r.close);
        assert!(calls().is_empty(), "nothing connected, nothing opened");
        // Releasing on the row where "Cafe" went is not the row that was pressed either.
        v.event(Event::MouseDown {
            x: down.0,
            y: down.1,
            primary: true,
        });
        let to = screen(&v, v.layout.rows[2]);
        v.event(Event::MouseUp {
            x: to.0,
            y: to.1,
            primary: true,
        });
        assert!(calls().is_empty());
    }

    #[test]
    fn a_press_on_a_network_that_is_gone_is_dropped() {
        let mut v = popover(wifi_state(three()));
        let (x, y) = screen(&v, v.layout.rows[1]);
        v.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        assert!(v.pressed.is_some());
        system(wifi_state(vec![
            net("Home", 90, true, true, true),
            net("Open", 70, false, false, false),
            net("Other", 60, true, false, true),
        ]));
        v.external_changed();
        assert!(v.pressed.is_none());
    }

    #[test]
    fn the_focus_follows_its_network_when_the_list_is_re_sorted() {
        let mut v = popover(wifi_state(three()));
        v.event(Event::Key(VK_DOWN));
        assert_eq!(v.focus, Some(Target::Network(1)), "Cafe");
        system(wifi_state(swapped()));
        v.external_changed();
        assert_eq!(v.focus, Some(Target::Network(2)), "Cafe moved down one row");
        assert!(!v.event(Event::Key(VK_RETURN)).close);
        assert_eq!(
            calls(),
            ["connect Cafe-profile"],
            "Enter connects the network that was focused, not the row"
        );
    }

    #[test]
    fn a_click_on_an_unknown_network_opens_the_wifi_settings_instead() {
        let mut v = popover(wifi_state(three()));
        let row = v.layout.rows[2];
        let r = click(&mut v, row);
        assert!(r.close);
        assert_eq!(calls(), ["open ms-settings:network-wifi"]);
        assert_eq!(WIFI_SETTINGS, "ms-settings:network-wifi");
    }

    #[test]
    fn the_connected_network_does_nothing() {
        let mut v = popover(wifi_state(three()));
        let row = v.layout.rows[0];
        let r = click(&mut v, row);
        assert!(!r.close && !r.redraw);
        assert!(calls().is_empty());
        // No hover plate either.
        let (x, y) = screen(&v, row);
        assert!(!v.event(Event::MouseMove { x, y }).redraw);
        assert_eq!(v.hover, None);
    }

    #[test]
    fn the_settings_row_opens_the_network_page_and_closes() {
        let mut v = popover(wifi_state(three()));
        let row = v.layout.settings;
        let r = click(&mut v, row);
        assert!(r.close);
        assert_eq!(calls(), ["open ms-settings:network"]);
        assert_eq!(NETWORK_SETTINGS, "ms-settings:network");
    }

    #[test]
    fn a_click_needs_the_press_and_the_release_on_the_same_row() {
        let mut v = popover(wifi_state(three()));
        let (x, y) = screen(&v, v.layout.rows[1]);
        v.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        assert!(calls().is_empty(), "the click is the release");
        let (x2, y2) = screen(&v, v.layout.rows[2]);
        assert!(
            !v.event(Event::MouseUp {
                x: x2,
                y: y2,
                primary: true
            })
            .close,
            "released elsewhere"
        );
        // A secondary button never clicks.
        v.event(Event::MouseDown {
            x,
            y,
            primary: false,
        });
        assert!(
            !v.event(Event::MouseUp {
                x,
                y,
                primary: false
            })
            .close
        );
        assert!(calls().is_empty());
    }

    #[test]
    fn the_keys_walk_the_rows_and_enter_presses() {
        let mut v = popover(wifi_state(three()));
        assert!(!v.event(Event::Key(VK_RETURN)).close, "nothing focused");
        assert!(v.event(Event::Key(VK_DOWN)).redraw);
        assert_eq!(v.focus, Some(Target::Network(1)));
        v.event(Event::Key(VK_TAB));
        assert_eq!(v.focus, Some(Target::Network(2)));
        v.event(Event::Key(VK_UP));
        assert_eq!(v.focus, Some(Target::Network(1)));
        assert!(
            !v.event(Event::Key(VK_SPACE)).close,
            "a connect keeps the popover open"
        );
        assert_eq!(calls(), ["connect Cafe-profile"]);
        v.event(Event::Key(VK_DOWN));
        v.event(Event::Key(VK_DOWN));
        assert_eq!(v.focus, Some(Target::Settings));
        assert!(v.event(Event::Key(VK_RETURN)).close);
        assert_eq!(calls(), ["open ms-settings:network"]);
        assert!(v.event(Event::Key(VK_ESCAPE)).close);
        let r = v.event(Event::Key(0x41));
        assert!(!r.close && !r.redraw);
    }

    #[test]
    fn hover_marks_a_control_and_leaving_clears_it() {
        let mut v = popover(wifi_state(three()));
        let (x, y) = screen(&v, v.layout.rows[1]);
        assert!(v.event(Event::MouseMove { x, y }).redraw);
        assert_eq!(v.hover, Some(Target::Network(1)));
        assert!(
            !v.event(Event::MouseMove { x, y }).redraw,
            "the same control again"
        );
        assert!(
            v.event(Event::MouseMove {
                x: v.glass.left + 1,
                y: v.glass.top + 1
            })
            .redraw
        );
        assert_eq!(v.hover, None);
    }

    #[test]
    fn a_press_asks_for_the_pressed_plate_and_a_release_elsewhere_clears_it() {
        let mut v = popover(wifi_state(three()));
        let (x, y) = screen(&v, v.layout.rows[1]);
        v.event(Event::MouseMove { x, y });
        assert!(
            v.event(Event::MouseDown {
                x,
                y,
                primary: true
            })
            .redraw
        );
        assert_eq!(
            v.pressed.as_ref().map(|(t, _)| *t),
            Some(Target::Network(1))
        );
        let r = v.event(Event::MouseUp {
            x: v.glass.left + 1,
            y: v.glass.top + 1,
            primary: true,
        });
        assert!(r.redraw && !r.close);
        assert!(v.pressed.is_none() && calls().is_empty());
        // A secondary button draws nothing.
        assert!(
            !v.event(Event::MouseDown {
                x,
                y,
                primary: false
            })
            .redraw
        );
    }

    #[test]
    fn a_press_never_stays_drawn_after_any_button_up_or_a_lost_capture() {
        let mut v = popover(wifi_state(three()));
        let (x, y) = screen(&v, v.layout.rows[1]);
        v.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        let r = v.event(Event::MouseUp {
            x,
            y,
            primary: false,
        });
        assert!(
            r.redraw && !r.close && v.pressed.is_none(),
            "the other button's release clears the plate, no connect"
        );
        v.event(Event::MouseDown {
            x,
            y,
            primary: true,
        });
        assert!(v.event(Event::CaptureLost).redraw);
        assert!(v.pressed.is_none() && calls().is_empty());
        assert!(!v.event(Event::CaptureLost).redraw);
    }

    #[test]
    fn it_is_centred_under_a_centred_anchor() {
        system(wifi_state(three()));
        let item = Rect {
            left: 900,
            top: 5,
            right: 932,
            bottom: 32,
        };
        let v = Network::with(
            Anchor::BelowCentred(item),
            work(),
            96,
            Hooks {
                read,
                connect,
                open_settings,
                scan,
                scan_done,
            },
            fixed_measure,
        );
        assert_eq!(v.glass.left + v.glass.right, item.left + item.right);
    }

    #[test]
    fn the_list_arriving_makes_the_popover_taller_and_places_it_again() {
        // Opened before the first read: "Searching…", one row.
        let mut searching = wifi_state(Vec::new());
        searching.listed = false;
        let mut v = popover(searching);
        assert_eq!(v.layout.rows.len(), 1);
        assert_eq!(v.placeholder(), Some(SEARCHING));
        let before = v.layout.h;
        assert_eq!(v.external_changed(), Reply::IDLE, "nothing changed");
        system(wifi_state(three()));
        let r = v.external_changed();
        assert!(r.redraw && !r.close);
        assert_eq!(v.layout.rows.len(), 3);
        assert_eq!(v.layout.h, before + 2 * style::ROW_H);
        assert_eq!(
            (v.glass.width(), v.glass.height()),
            (v.layout.w, v.layout.h)
        );
        assert_eq!(v.glass.top, 32 + style::ANCHOR_GAP);
        assert_eq!(v.placeholder(), None);
    }

    #[test]
    fn an_empty_list_says_so_once_it_was_read() {
        let v = popover(wifi_state(Vec::new()));
        assert_eq!(v.placeholder(), Some(NONE_FOUND));
        let mut ethernet = wifi_state(Vec::new());
        ethernet.wifi_adapter = false;
        ethernet.kind = Some(Kind::Wired);
        let v = popover(ethernet);
        assert_eq!(v.placeholder(), None, "no Wi-Fi adapter: no Wi-Fi section");
        assert!(v.layout.header.is_none() && v.layout.rows.is_empty());
    }

    #[test]
    fn a_focus_on_a_row_that_went_is_dropped() {
        let mut v = popover(wifi_state(three()));
        v.event(Event::Key(VK_DOWN));
        v.event(Event::Key(VK_DOWN));
        assert_eq!(v.focus, Some(Target::Network(2)));
        system(wifi_state(vec![net("Home", 90, true, true, true)]));
        assert!(v.external_changed().redraw);
        assert_eq!(v.focus, None);
    }

    #[test]
    fn the_service_going_away_closes_the_popover() {
        let mut v = popover(wifi_state(three()));
        system(State::default());
        assert!(v.external_changed().close);
    }

    #[test]
    fn only_the_first_networks_are_shown() {
        let names: Vec<String> = (0..14).map(|i| format!("Net {i}")).collect();
        let many: Vec<WifiNetwork> = names
            .iter()
            .map(|n| net(n, 50, true, false, false))
            .collect();
        let v = popover(wifi_state(many));
        assert_eq!(v.state.networks.len(), MAX_NETWORKS);
        assert_eq!(v.layout.rows.len(), MAX_NETWORKS);
    }
}
