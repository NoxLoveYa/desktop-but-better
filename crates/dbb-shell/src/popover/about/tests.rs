use super::*;
use crate::popover::PIN_BTN;
use std::cell::RefCell;

thread_local! {
    static OPENED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn record(target: &str) {
    OPENED.with(|o| o.borrow_mut().push(target.to_string()));
}

fn opened() -> Vec<String> {
    OPENED.with(|o| std::mem::take(&mut *o.borrow_mut()))
}

fn work() -> Rect {
    Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 1080 - 85,
    }
}

fn about(credits: Option<&str>) -> About {
    opened();
    let anchor = Anchor::Below(Rect {
        left: 10,
        top: 5,
        right: 60,
        bottom: 32,
    });
    About::with(
        anchor,
        work(),
        96,
        "0.3.1",
        credits.map(PathBuf::from),
        record,
        fixed_measure,
    )
}

/// Half an em per character: no GDI (measuring on parallel test threads is not stable).
fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
    (
        s.chars().count() as i32 * style.px as i32 / 2 + 4,
        style.px as i32 + 5,
    )
}

fn centre(a: &About, link: usize) -> (i32, i32) {
    let [x, y] = a.layout.links[link].centre();
    (a.glass.left + x as i32, a.glass.top + y as i32)
}

fn click(a: &mut About, link: usize) -> Reply {
    let (x, y) = centre(a, link);
    a.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    a.event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

#[test]
fn the_credits_link_prefers_the_installed_file_and_falls_back_to_the_repository() {
    assert_eq!(
        link_target(0, Some(Path::new(r"C:\dbb\CREDITS.md"))),
        r"C:\dbb\CREDITS.md"
    );
    assert_eq!(
        link_target(0, None),
        "https://github.com/NoxLoveYa/desktop-but-better/blob/main/CREDITS.md"
    );
    assert_eq!(
        link_target(1, Some(Path::new(r"C:\dbb\CREDITS.md"))),
        REPO_URL
    );
    assert_eq!(link_target(1, None), REPO_URL);
}

#[test]
fn the_layout_stacks_the_rows_inside_the_padding() {
    let l = Layout::new(
        96,
        Widths {
            title: 100,
            lines: 90,
            link: 120,
        },
    );
    assert_eq!(l.w, MIN_W);
    let rows = [
        l.title,
        l.version,
        l.licence,
        l.separator,
        l.links[0],
        l.links[1],
    ];
    assert_eq!(rows[0].y, 6);
    for pair in rows.windows(2) {
        assert_eq!(pair[0].y + pair[0].h, pair[1].y, "no gap, no overlap");
    }
    assert!(rows.iter().all(|r| r.x == 6 && r.w == l.w - 12));
    assert_eq!(l.h, l.links[1].y + l.links[1].h + 6);
    assert_eq!(l.links[0].h, style::ROW_H);
}

#[test]
fn a_wide_text_widens_the_popover_and_the_scale_grows_it() {
    let wide = Layout::new(
        96,
        Widths {
            title: 100,
            lines: 90,
            link: 300,
        },
    );
    assert_eq!(wide.w, 300 + style::HINT_GAP + 2 * (6 + 10));
    let long_title = Layout::new(
        96,
        Widths {
            title: 400,
            lines: 0,
            link: 0,
        },
    );
    assert_eq!(
        long_title.w,
        400 + pin_room(96) + 2 * (6 + 10),
        "the title leaves room for the pin button"
    );
    let big = Layout::new(
        192,
        Widths {
            title: 100,
            lines: 90,
            link: 120,
        },
    );
    assert_eq!(
        (big.w, big.h),
        (2 * MIN_W, 2 * Layout::new(96, Widths::default()).h)
    );
}

#[test]
fn a_very_wide_text_stops_widening_the_popover_at_the_maximum() {
    let huge = Layout::new(
        96,
        Widths {
            title: 5000,
            lines: 0,
            link: 0,
        },
    );
    assert_eq!(huge.w, MAX_W);
    assert_eq!(
        Layout::new(
            192,
            Widths {
                title: 5000,
                lines: 0,
                link: 0
            }
        )
        .w,
        2 * MAX_W
    );
    assert_eq!(
        Layout::new(
            96,
            Widths {
                title: 300,
                lines: 0,
                link: 0
            }
        )
        .w,
        300 + pin_room(96) + 2 * (6 + 10),
        "below the maximum nothing changes"
    );
}

#[test]
fn the_pin_button_ends_the_title_row_and_covers_no_text_or_link() {
    for (dpi, title) in [(96, 100), (96, 5000), (144, 140), (192, 100)] {
        let l = Layout::new(
            dpi,
            Widths {
                title,
                lines: 90,
                link: 120,
            },
        );
        let pin = l.pin;
        assert_eq!(
            (pin.x + pin.w, pin.w),
            (l.title.x + l.title.w, px(PIN_BTN, dpi)),
            "flush right in the title row"
        );
        assert!(
            pin.y >= l.title.y && pin.y + pin.h <= l.title.y + l.title.h,
            "{pin:?} in {:?}",
            l.title
        );
        // The title text starts `inset` in and is `title` wide (up to what the popover can hold): the button is right of it.
        let inset = px(style::ROW_PAD_X, dpi);
        if l.w < px(MAX_W, dpi) {
            assert!(
                l.title.x + inset + title <= pin.x,
                "the title ends before the button"
            );
        }
        let [x, y] = pin.centre();
        assert_eq!(l.link_at(x as i32, y as i32), None);
    }
}

#[test]
fn a_click_on_the_pin_button_pins_and_a_click_on_a_link_still_opens_it() {
    use crate::popup::Content;
    let a = about(None);
    let at = |a: &About, r: IRect| (a.glass.left + r.x + r.w / 2, a.glass.top + r.y + r.h / 2);
    let (pin_at, link_at) = (at(&a, a.layout.pin), at(&a, a.layout.links[0]));
    let mut p = super::super::pin::Pin::new(a, false);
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
    assert!(opened().is_empty(), "the pin is no link");
    p.event(Event::MouseDown {
        x: link_at.0,
        y: link_at.1,
        primary: true,
    });
    let r = p.event(Event::MouseUp {
        x: link_at.0,
        y: link_at.1,
        primary: true,
    });
    assert_eq!(opened().len(), 1);
    assert!(!r.close, "pinned: the link opens and the popover stays");
    assert_eq!(p.take_pin_request(), None);
}

#[test]
fn links_are_found_by_position_and_nothing_else_is() {
    let l = Layout::new(96, Widths::default());
    for i in 0..2 {
        let [x, y] = l.links[i].centre();
        assert_eq!(l.link_at(x as i32, y as i32), Some(i));
    }
    let [x, y] = l.licence.centre();
    assert_eq!(l.link_at(x as i32, y as i32), None);
    assert_eq!(l.link_at(0, 0), None);
}

#[test]
fn it_opens_under_its_anchor_with_the_version_line() {
    let mut a = about(None);
    assert_eq!(a.version_line, "Version 0.3.1");
    assert_eq!((a.glass.left, a.glass.top), (10, 32 + style::ANCHOR_GAP));
    assert_eq!(
        (a.glass.width(), a.glass.height()),
        (a.layout.w, a.layout.h)
    );
    assert_eq!(a.max_levels(), 1);
    let plans = a.plan();
    assert_eq!((plans.len(), plans[0].glass), (1, a.glass));
}

#[test]
fn a_click_on_a_link_opens_it_and_closes() {
    let mut a = about(Some(r"C:\dbb\CREDITS.md"));
    let r = click(&mut a, 0);
    assert!(r.close);
    assert_eq!(opened(), [r"C:\dbb\CREDITS.md"]);
    let mut a = about(None);
    assert!(click(&mut a, 1).close);
    assert_eq!(opened(), [REPO_URL]);
}

#[test]
fn a_click_needs_the_press_and_the_release_on_the_same_link_with_the_primary_button() {
    let mut a = about(None);
    let (x0, y0) = centre(&a, 0);
    let (x1, y1) = centre(&a, 1);
    a.event(Event::MouseDown {
        x: x0,
        y: y0,
        primary: true,
    });
    assert!(
        !a.event(Event::MouseUp {
            x: x1,
            y: y1,
            primary: true
        })
        .close
    );
    assert!(
        !a.event(Event::MouseUp {
            x: x0,
            y: y0,
            primary: true
        })
        .close,
        "no press, no click"
    );
    a.event(Event::MouseDown {
        x: x0,
        y: y0,
        primary: false,
    });
    assert!(
        !a.event(Event::MouseUp {
            x: x0,
            y: y0,
            primary: false
        })
        .close
    );
    // A press on the text rows opens nothing.
    let [tx, ty] = a.layout.licence.centre();
    let (tx, ty) = (a.glass.left + tx as i32, a.glass.top + ty as i32);
    a.event(Event::MouseDown {
        x: tx,
        y: ty,
        primary: true,
    });
    assert!(
        !a.event(Event::MouseUp {
            x: tx,
            y: ty,
            primary: true
        })
        .close
    );
    assert!(opened().is_empty());
}

#[test]
fn hover_lights_a_link_and_leaving_clears_it() {
    let mut a = about(None);
    let (x, y) = centre(&a, 1);
    assert!(a.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(a.selected, Some(1));
    assert!(
        !a.event(Event::MouseMove { x, y }).redraw,
        "the same row again"
    );
    assert!(
        a.event(Event::MouseMove {
            x: a.glass.left + 2,
            y: a.glass.top + 2
        })
        .redraw
    );
    assert_eq!(a.selected, None);
}

#[test]
fn a_press_asks_for_the_pressed_plate_and_a_release_elsewhere_clears_it() {
    let mut a = about(None);
    let (x, y) = centre(&a, 0);
    a.event(Event::MouseMove { x, y });
    assert!(
        a.event(Event::MouseDown {
            x,
            y,
            primary: true
        })
        .redraw
    );
    assert_eq!(a.pressed, Some(0));
    let r = a.event(Event::MouseUp {
        x: a.glass.left + 2,
        y: a.glass.top + 2,
        primary: true,
    });
    assert!(r.redraw && !r.close);
    assert_eq!(a.pressed, None);
    assert!(opened().is_empty());
    assert!(
        !a.event(Event::MouseDown {
            x,
            y,
            primary: false
        })
        .redraw,
        "a secondary button draws nothing"
    );
}

#[test]
fn a_press_never_stays_drawn_after_any_button_up_or_a_lost_capture() {
    let mut a = about(None);
    let (x, y) = centre(&a, 0);
    a.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    // The other button's release ends the press too: the plate goes back to the hover one.
    let r = a.event(Event::MouseUp {
        x,
        y,
        primary: false,
    });
    assert!(r.redraw && !r.close);
    assert_eq!(a.pressed, None);
    // The capture is lost while pressed: nothing will release it.
    a.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(a.event(Event::CaptureLost).redraw);
    assert_eq!(a.pressed, None);
    assert!(
        !a.event(Event::CaptureLost).redraw,
        "nothing pressed, nothing to draw"
    );
}

#[test]
fn the_keyboard_picks_a_link_and_opens_it() {
    let mut a = about(None);
    assert!(
        !a.event(Event::Key(VK_RETURN)).close,
        "nothing is picked yet"
    );
    assert!(a.event(Event::Key(VK_DOWN)).redraw);
    assert_eq!(a.selected, Some(0));
    a.event(Event::Key(VK_TAB));
    assert_eq!(a.selected, Some(1));
    a.event(Event::Key(VK_DOWN));
    assert_eq!(a.selected, Some(0), "wraps");
    a.event(Event::Key(VK_UP));
    assert_eq!(a.selected, Some(1), "wraps back");
    let r = a.event(Event::Key(VK_SPACE));
    assert!(r.close);
    assert_eq!(opened(), [REPO_URL]);
    // Up from nothing starts at the last link.
    let mut a = about(None);
    a.event(Event::Key(VK_UP));
    assert_eq!(a.selected, Some(1));
    assert!(a.event(Event::Key(VK_RETURN)).close);
}

#[test]
fn escape_closes_without_opening_anything() {
    let mut a = about(None);
    assert!(a.event(Event::Key(VK_ESCAPE)).close);
    assert!(opened().is_empty());
    let mut a = about(None);
    for e in [Event::Char('x'), Event::Timer, Event::Key(0x41)] {
        let r = a.event(e);
        assert!(!r.close && !r.redraw, "{e:?}");
    }
}
