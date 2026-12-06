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
