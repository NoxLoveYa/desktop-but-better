use super::*;

#[test]
fn the_menus_hang_below_the_item() {
    let rect = Rect {
        left: 10,
        top: 4,
        right: 60,
        bottom: 28,
    };
    let a = Anchor {
        rect,
        device: r"\\.\DISPLAY1".into(),
        dpi: 96,
    };
    assert_eq!(below(&a), popup::Anchor::Below(rect));
}

#[test]
fn the_volume_popover_is_asked_for_under_the_speaker() {
    let rect = Rect {
        left: 1640,
        top: 4,
        right: 1672,
        bottom: 28,
    };
    open_volume(Anchor {
        rect,
        device: r"\\.\DISPLAY1".into(),
        dpi: 96,
    });
    assert_eq!(
        popover::take_pending(),
        Some(popover::Request::Volume {
            anchor: popup::Anchor::BelowCentred(rect)
        })
    );
}

#[test]
fn the_network_popover_is_asked_for_under_the_network_glyph() {
    let rect = Rect {
        left: 1670,
        top: 4,
        right: 1702,
        bottom: 28,
    };
    open_network(Anchor {
        rect,
        device: r"\\.\DISPLAY1".into(),
        dpi: 96,
    });
    assert_eq!(
        popover::take_pending(),
        Some(popover::Request::Network {
            anchor: popup::Anchor::BelowCentred(rect)
        })
    );
}

#[test]
fn the_battery_popover_is_asked_for_under_the_battery_item() {
    let rect = Rect {
        left: 1690,
        top: 4,
        right: 1750,
        bottom: 28,
    };
    open_battery(Anchor {
        rect,
        device: r"\\.\DISPLAY1".into(),
        dpi: 96,
    });
    assert_eq!(
        popover::take_pending(),
        Some(popover::Request::Battery {
            anchor: popup::Anchor::BelowCentred(rect)
        })
    );
}

#[test]
fn the_tray_popover_is_asked_for_under_the_chevron() {
    let rect = Rect {
        left: 1600,
        top: 4,
        right: 1630,
        bottom: 28,
    };
    open_tray(Anchor {
        rect,
        device: r"\\.\DISPLAY1".into(),
        dpi: 96,
    });
    assert_eq!(
        popover::take_pending(),
        Some(popover::Request::Tray {
            anchor: popup::Anchor::BelowCentred(rect)
        })
    );
}

#[test]
fn the_calendar_is_asked_for_under_the_clock() {
    let rect = Rect {
        left: 1700,
        top: 4,
        right: 1820,
        bottom: 28,
    };
    open_calendar(Anchor {
        rect,
        device: r"\\.\DISPLAY1".into(),
        dpi: 96,
    });
    assert_eq!(
        popover::take_pending(),
        Some(popover::Request::Calendar {
            anchor: popup::Anchor::BelowCentred(rect)
        })
    );
}
