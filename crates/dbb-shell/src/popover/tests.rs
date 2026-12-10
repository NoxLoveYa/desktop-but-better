use super::*;
use crate::glass_window::{Look, Paint};

#[test]
fn a_box_contains_its_top_left_and_not_its_far_edges() {
    let r = IRect {
        x: 10,
        y: 20,
        w: 30,
        h: 40,
    };
    assert!(r.contains(10, 20) && r.contains(39, 59));
    assert!(!r.contains(40, 30) && !r.contains(20, 60) && !r.contains(9, 30));
    assert_eq!(r.centre(), [25.0, 40.0]);
    let s = r.shifted([12.0, 12.0]);
    assert_eq!((s.x, s.y, s.w, s.h), (22.0, 32.0, 30.0, 40.0));
}

#[test]
fn a_popover_that_fits_keeps_its_scale_and_one_that_does_not_shrinks_to_the_work_area() {
    let work = Rect {
        left: 0,
        top: 37,
        right: 1280,
        bottom: 720 - 85,
    };
    assert_eq!(fit_dpi(96, (738, 450), work), 96, "fits");
    assert_eq!(fit_dpi(96, (1280, 598), work), 96, "exactly the work area");
    // 786 x 786 at 288 dpi in a 1280 x 598 work area: scaled by 598 / 786, a little under.
    let fit = fit_dpi(288, (786, 786), work);
    assert!(
        fit < 288 && fit >= (288.0 * 598.0 / 786.0 * 0.97) as u32,
        "{fit}"
    );
    // The width can be the one that does not fit.
    let narrow = Rect {
        left: 0,
        top: 0,
        right: 400,
        bottom: 2000,
    };
    assert!(fit_dpi(96, (800, 300), narrow) < 96);
    // Never below the floor, never above the dpi it was asked for.
    assert_eq!(fit_dpi(96, (100_000, 100_000), work), MIN_FIT_DPI);
    assert_eq!(fit_dpi(16, (100_000, 100_000), work), 16);
}

#[test]
fn asking_for_a_pinned_widget_closes_it_and_gives_back_a_handed_over_foreground() {
    let mut given_back = 0;
    assert!(toggles_pinned(
        "volume",
        |id| id == "volume",
        || given_back += 1
    ));
    assert_eq!(given_back, 1, "the menu's foreground has nobody to take it");
    // Not pinned: it opens normally, which takes the handover itself.
    assert!(!toggles_pinned("volume", |_| false, || given_back += 1));
    assert_eq!(given_back, 1);
}

#[test]
fn a_pinned_popover_is_made_again_only_when_its_monitor_or_the_high_contrast_colours_changed() {
    let work = Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 1000,
    };
    let hc = Hc {
        text: [1.0; 4],
        highlight: [0.0, 1.0, 1.0, 1.0],
        highlight_text: [0.0; 4],
        gray: [0.5; 4],
    };
    let made = Made {
        request: Request::Calendar {
            anchor: Anchor::Point { x: 1, y: 1 },
        },
        work,
        dpi: 96,
        hc,
        accent: crate::accent::DEFAULT,
    };
    assert!(
        !made.stale(Some((work, 96)), hc),
        "nothing changed (a monitor change elsewhere)"
    );
    assert!(!made.accent_stale(crate::accent::DEFAULT));
    assert!(made.accent_stale([1.0, 0.5, 0.0]), "another accent colour");
    assert!(
        !made.stale(None, hc),
        "the monitor is unknown: nothing to compare"
    );
    assert!(made.stale(Some((work, 144)), hc), "scale");
    assert!(
        made.stale(
            Some((
                Rect {
                    bottom: 960,
                    ..work
                },
                96
            )),
            hc
        ),
        "work area (a bar was resized)"
    );
    let other = Hc {
        highlight: [1.0, 1.0, 0.0, 1.0],
        ..hc
    };
    assert!(made.stale(Some((work, 96)), other), "high-contrast theme");
}

#[test]
fn a_request_hands_out_its_anchor() {
    let a = Anchor::Below(Rect {
        left: 1,
        top: 2,
        right: 3,
        bottom: 4,
    });
    assert_eq!(Request::Calendar { anchor: a }.anchor(), a);
    assert_eq!(Request::About { anchor: a }.anchor(), a);
    assert_eq!(Request::Volume { anchor: a }.anchor(), a);
    assert_eq!(Request::Network { anchor: a }.anchor(), a);
    assert_eq!(Request::Battery { anchor: a }.anchor(), a);
    assert_eq!(Request::Display { anchor: a }.anchor(), a);
    assert_eq!(Request::Keyboard { anchor: a }.anchor(), a);
    assert_eq!(Request::Bluetooth { anchor: a }.anchor(), a);
    assert_eq!(Request::Stats { anchor: a }.anchor(), a);
    assert_eq!(Request::Tray { anchor: a }.anchor(), a);
    assert_eq!(Request::Media { anchor: a }.anchor(), a);
}

#[test]
fn each_widget_has_its_own_pin_id_and_the_dev_flag_names_them() {
    let a = Anchor::Point { x: 1, y: 1 };
    let ids = [
        Request::Calendar { anchor: a }.id(),
        Request::About { anchor: a }.id(),
        Request::Volume { anchor: a }.id(),
        Request::Network { anchor: a }.id(),
        Request::Battery { anchor: a }.id(),
        Request::Display { anchor: a }.id(),
        Request::Keyboard { anchor: a }.id(),
        Request::Bluetooth { anchor: a }.id(),
        Request::Stats { anchor: a }.id(),
        Request::Tray { anchor: a }.id(),
        Request::Media { anchor: a }.id(),
    ];
    assert_eq!(
        ids,
        [
            "calendar",
            "about",
            "volume",
            "network",
            "battery",
            "display",
            "keyboard",
            "bluetooth",
            "stats",
            "tray",
            "media"
        ]
    );
    for id in ids {
        assert!(
            crate::app::DevPopover::parse(id).is_some(),
            "--pin-popover {id}"
        );
    }
    // The confirmation is opened by the app, never by the dev flag.
    assert_eq!(
        Request::DisplayConfirm { anchor: a }.id(),
        crate::display::CONFIRM_ID
    );
}

#[test]
fn the_keyboard_bluetooth_and_stats_popovers_carry_their_pin_ids_and_leave_room_for_the_pin() {
    use pin::Pinnable;

    let work = dbb_win::backdrop::Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    let anchor = Anchor::Point { x: 1000, y: 40 };
    let mut keyboard = keyboard::Keyboard::new(anchor, work, 96);
    let mut bluetooth = bluetooth::Bluetooth::new(anchor, work, 96);
    let mut stats = stats::Stats::new(anchor, work, 96);
    let popovers: [(&str, &mut dyn Pinnable); 3] = [
        ("keyboard", &mut keyboard),
        ("bluetooth", &mut bluetooth),
        ("stats", &mut stats),
    ];
    for (id, popover) in popovers {
        assert_eq!(popover.id(), id);
        // One window; the pin button is inside the glass, in its first row.
        let plan = popover.plan();
        assert_eq!(plan.len(), 1, "{id}");
        let (w, h) = (plan[0].glass.width(), plan[0].glass.height());
        let pin = popover.pin_rect();
        assert!(
            pin.x >= 0 && pin.y >= 0 && pin.x + pin.w <= w && pin.y + pin.h <= h && pin.w > 0,
            "{id}: {pin:?} in {w}x{h}"
        );
        assert!(plan[0].glass.left >= work.left && plan[0].glass.right <= work.right);
    }
}

#[test]
fn the_pin_box_ends_a_row_centred_on_its_height_and_scales() {
    let row = IRect {
        x: 6,
        y: 6,
        w: 268,
        h: 44,
    };
    let pin = pin_box(row, 96);
    assert_eq!(
        pin,
        IRect {
            x: 6 + 268 - 24,
            y: 6 + (44 - 24) / 2,
            w: 24,
            h: 24
        }
    );
    assert_eq!(pin_room(96), 28);
    let big = pin_box(row, 192);
    assert_eq!((big.w, big.x + big.w), (48, row.x + row.w));
    assert_eq!(pin_room(192), 56);
}

#[test]
fn the_latest_request_wins_and_is_taken_once() {
    let a = Anchor::Point { x: 1, y: 1 };
    let b = Anchor::Point { x: 2, y: 2 };
    // No app window in a test: `submit` only keeps the request.
    submit(Request::Calendar { anchor: a });
    submit(Request::About { anchor: b });
    assert_eq!(take_pending(), Some(Request::About { anchor: b }));
    assert_eq!(take_pending(), None);
}

#[test]
fn today_takes_the_accent_and_high_contrast_the_system_highlight() {
    let hc = Hc {
        text: [1.0; 4],
        highlight: [0.0, 1.0, 1.0, 1.0],
        highlight_text: [0.0, 0.0, 0.0, 1.0],
        gray: [0.5; 4],
    };
    // The dbb blue and white ink until `accent.color` says otherwise.
    let blue = [0x3d as f32 / 255.0, 0x7b as f32 / 255.0, 1.0, 1.0];
    assert_eq!(accent(&Look::default(), &hc), (blue, [1.0; 4]));
    let look = Look {
        paint: Paint::HighContrast([0.0; 3]),
        ..Look::default()
    };
    assert_eq!(accent(&look, &hc), (hc.highlight, hc.highlight_text));
}

#[test]
fn today_follows_the_resolved_accent_with_the_ink_for_its_luma_but_not_in_high_contrast() {
    let hc = Hc {
        text: [1.0; 4],
        highlight: [0.0, 1.0, 1.0, 1.0],
        highlight_text: [0.0, 0.0, 0.0, 1.0],
        gray: [0.5; 4],
    };
    crate::accent::set([1.0, 0.9, 0.0], false);
    let (fill, ink) = accent(&Look::default(), &hc);
    assert_eq!(fill, [1.0, 0.9, 0.0, 1.0]);
    assert_eq!(
        ink[..3],
        crate::top_bar::style::DARK_TEXT,
        "yellow takes dark ink"
    );
    let look = Look {
        paint: Paint::HighContrast([0.0; 3]),
        ..Look::default()
    };
    assert_eq!(
        accent(&look, &hc),
        (hc.highlight, hc.highlight_text),
        "high contrast keeps the system highlight"
    );
}
