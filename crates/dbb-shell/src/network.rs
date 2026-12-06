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
mod tests {
    use super::*;

    fn state(connectivity: Connectivity, kind: Option<Kind>, bars: u8) -> State {
        State {
            available: true,
            connectivity,
            kind,
            bars,
            ..State::default()
        }
    }

    #[test]
    fn the_glyph_follows_the_connection() {
        use Connectivity::{Internet, Local, None as Off};
        assert_eq!(
            glyph_for(&state(Internet, Some(Kind::Wired), 0)),
            Some(Glyph::Ethernet)
        );
        assert_eq!(
            glyph_for(&state(Internet, None, 0)),
            Some(Glyph::Ethernet),
            "reaches the internet by an unknown adapter"
        );
        assert_eq!(
            glyph_for(&state(Local, Some(Kind::WiFi), 3)),
            Some(Glyph::NoInternet),
            "no internet beats the bars"
        );
        assert_eq!(
            glyph_for(&state(Local, Some(Kind::Wired), 0)),
            Some(Glyph::NoInternet)
        );
        assert_eq!(glyph_for(&state(Off, None, 0)), Some(Glyph::NetworkOff));
        assert_eq!(
            glyph_for(&state(Off, Some(Kind::WiFi), 2)),
            Some(Glyph::NetworkOff)
        );
    }

    #[test]
    fn wifi_shows_its_bars() {
        let wifi = |bars| glyph_for(&state(Connectivity::Internet, Some(Kind::WiFi), bars));
        assert_eq!(
            [wifi(0), wifi(1), wifi(2), wifi(3)],
            [
                Some(Glyph::Wifi0),
                Some(Glyph::Wifi1),
                Some(Glyph::Wifi2),
                Some(Glyph::Wifi3)
            ]
        );
        assert_eq!(wifi(9), Some(Glyph::Wifi3), "past the top is the top");
    }

    #[test]
    fn no_network_service_means_no_item() {
        assert_eq!(glyph_for(&State::default()), None);
        assert_eq!(
            glyph_for(&State {
                available: false,
                connectivity: Connectivity::Internet,
                ..State::default()
            }),
            None
        );
    }

    #[test]
    fn the_title_is_the_name_then_the_kind_then_not_connected() {
        let mut s = state(Connectivity::Internet, Some(Kind::WiFi), 2);
        s.name = "Home".into();
        assert_eq!(title(&s), "Home");
        s.name = "  ".into();
        assert_eq!(title(&s), "Wi-Fi");
        s.kind = Some(Kind::Wired);
        assert_eq!(title(&s), "Ethernet");
        s.name = "Home".into();
        s.connectivity = Connectivity::None;
        assert_eq!(
            title(&s),
            "Not connected",
            "a stale name is not shown without a connection"
        );
    }

    #[test]
    fn the_detail_says_the_kind_and_the_reach() {
        let mut s = state(Connectivity::Internet, Some(Kind::WiFi), 2);
        assert_eq!(detail(&s), "Wi-Fi · Internet access");
        s.connectivity = Connectivity::Local;
        s.kind = Some(Kind::Wired);
        assert_eq!(detail(&s), "Ethernet · No internet access");
        s.connectivity = Connectivity::None;
        assert_eq!(detail(&s), "No network cable or Wi-Fi");
        s.wifi_adapter = true;
        assert_eq!(detail(&s), "Wi-Fi is not connected");
    }
}
