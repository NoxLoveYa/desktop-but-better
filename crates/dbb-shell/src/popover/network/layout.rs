//! The boxes of the network popover, who a press belongs to, and the order the focus walks the controls.

use dbb_win::network::{Attempt, State, WifiNetwork};
use windows::core::GUID;

use super::super::{pin_box, pin_room, IRect};
use super::{
    px, style, CONNECTING, CONNECT_FAILED, CONN_GAP, CONN_H, CONN_ICON, HEADER, ICON_SPACE, MAX_W,
    MIN_W,
};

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
pub(super) fn pressable(n: &WifiNetwork) -> bool {
    !n.connected
}

/// Who a target is, independent of the row it is on: a scan can re-sort the list between a press and its release. A
/// network is its SSID on its adapter; the settings row has no key.
pub(super) type Key = Option<(String, GUID)>;

pub(super) fn key_of(networks: &[WifiNetwork], t: Target) -> Key {
    match t {
        Target::Network(i) => networks.get(i).map(|n| (n.ssid.clone(), n.interface)),
        Target::Settings => None,
    }
}

/// Where the network with `key` is now (a pressable one); `None` when it is gone.
pub(super) fn find(networks: &[WifiNetwork], key: &(String, GUID)) -> Option<usize> {
    networks
        .iter()
        .position(|n| n.ssid == key.0 && n.interface == key.1 && pressable(n))
}

/// The text of the Wi-Fi header: the name of the section, or how the last connect went.
pub(super) fn header_text(state: &State) -> &'static str {
    match state.attempt {
        Attempt::None => HEADER,
        Attempt::Connecting => CONNECTING,
        Attempt::Failed => CONNECT_FAILED,
    }
}

/// The controls in the order Tab and the arrows walk them: the pressable networks, then the settings row.
pub(super) fn order(networks: &[WifiNetwork]) -> Vec<Target> {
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
pub(super) fn step_focus(order: &[Target], focus: Option<Target>, step: i32) -> Option<Target> {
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
