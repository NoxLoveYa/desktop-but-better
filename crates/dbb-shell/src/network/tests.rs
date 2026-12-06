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
