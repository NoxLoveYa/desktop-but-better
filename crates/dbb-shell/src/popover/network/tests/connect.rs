use super::*;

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
