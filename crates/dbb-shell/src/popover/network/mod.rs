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

use dbb_glass::{Alpha, RectF};
use dbb_win::{
    backdrop::Rect,
    glyph::{self, Glyph},
    network::{self as sys, State, WifiNetwork, MAX_NETWORKS},
    text::TextStyle,
};

use super::{
    measure, pin::Pinnable, plan as plan_of, IRect, Measurer, VK_DOWN, VK_ESCAPE, VK_RETURN,
    VK_SPACE, VK_TAB, VK_UP,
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

mod layout;
mod paint;

use layout::{find, key_of, order, pressable, step_focus, Key};
pub use layout::{Layout, Target, Widths};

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
        let plated = self.paint_plate(win, origin, &pal);
        self.paint_connection(win, origin, &pal);
        self.paint_separators(win, origin, &pal);
        self.paint_header(win, origin, &pal);
        self.paint_networks(win, origin, &pal, plated);
        self.paint_settings(win, origin, &pal, plated);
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
mod tests;
