//! The network status item's logic that is not drawing (`docs/visual-design.md` 4): which glyph a state gets, the texts
//! of the current connection, and the service that tells the app when the state changed.
//!
//! The work is `dbb_win::network` (a worker thread that blocks until the system reports a change). Here [`start`] hands
//! it the function that posts [`crate::msgs::WM_APP_NETWORK`] to the app window; nothing runs in between.

use dbb_win::{
    glyph::Glyph,
    network::{Connectivity, Kind, State},
};

/// The glyph of the item for `state`: the Wi-Fi fan with the bars of the signal, Ethernet, the globe with the
/// exclamation mark when the network reaches no internet, the crossed fan without a connection. `None` when the system's
/// network service does not answer (no item).
pub fn glyph_for(state: &State) -> Option<Glyph> {
    if !state.available {
        return None;
    }
    Some(match state.connectivity {
        Connectivity::None => Glyph::NetworkOff,
        Connectivity::Local => Glyph::NoInternet,
        Connectivity::Internet => match state.kind {
            Some(Kind::WiFi) => wifi_glyph(state.bars),
            _ => Glyph::Ethernet,
        },
    })
}

/// The Wi-Fi fan with `bars` (0 to 3) arcs.
pub fn wifi_glyph(bars: u8) -> Glyph {
    match bars {
        0 => Glyph::Wifi0,
        1 => Glyph::Wifi1,
        2 => Glyph::Wifi2,
        _ => Glyph::Wifi3,
    }
}

/// What the popover calls the kind of the connection.
fn kind_label(kind: Option<Kind>) -> &'static str {
    match kind {
        Some(Kind::WiFi) => "Wi-Fi",
        _ => "Ethernet",
    }
}

/// The first line of the popover: the network's name (the SSID), else the kind of the connection, else "Not connected".
pub fn title(state: &State) -> String {
    if state.connectivity == Connectivity::None {
        return "Not connected".into();
    }
    if state.name.trim().is_empty() {
        kind_label(state.kind).into()
    } else {
        state.name.clone()
    }
}

/// The second line: the kind of the connection and whether the internet is reachable.
pub fn detail(state: &State) -> String {
    match state.connectivity {
        Connectivity::None => if state.wifi_adapter {
            "Wi-Fi is not connected"
        } else {
            "No network cable or Wi-Fi"
        }
        .into(),
        Connectivity::Local => format!("{} · No internet access", kind_label(state.kind)),
        Connectivity::Internet => format!("{} · Internet access", kind_label(state.kind)),
    }
}

/// Starts the network service; its changes post `WM_APP_NETWORK` to the app window. Harmless when it runs already.
pub fn start() {
    if let Err(e) = dbb_win::network::start(crate::msgs::post_network) {
        log::warn!("network: {e}");
    }
}

/// Stops the network service (the setting went off, or the UI leaves).
pub fn stop() {
    dbb_win::network::stop();
}

#[cfg(test)]
mod tests;
