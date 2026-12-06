use super::*;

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
