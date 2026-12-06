use super::*;
use crate::tray::model::Image;
use dbb_win::text::TextStyle;
use dbb_win::tray::table::{
    NIN_KEYSELECT, NIN_SELECT, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_RBUTTONDOWN, WM_RBUTTONUP,
};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

thread_local! {
    static ICONS: RefCell<Vec<IconView>> = const { RefCell::new(Vec::new()) };
    static SENT: RefCell<Vec<Delivery>> = const { RefCell::new(Vec::new()) };
    static ENABLED: Cell<bool> = const { Cell::new(true) };
    static CLOCK: Cell<u32> = const { Cell::new(10_000) };
}

fn view(uid: u32, version: u32, show_tip: bool) -> IconView {
    IconView {
        key: IconKey::Id {
            hwnd: 0x100 + uid as isize,
            uid,
        },
        hwnd: 0x100 + uid as isize,
        uid,
        version,
        callback_msg: 0x0400 + uid,
        tip: format!("App {uid}\nsecond line"),
        show_tip,
        image: Some(Arc::new(Image::new(1, 1, vec![uid as u8, 0, 0, 255]))),
        pid: 4000 + uid,
    }
}

fn system(icons: Vec<IconView>) {
    ICONS.with(|i| *i.borrow_mut() = icons);
    SENT.with(|s| s.borrow_mut().clear());
    ENABLED.with(|e| e.set(true));
    CLOCK.with(|c| c.set(10_000));
}

fn sent() -> Vec<Delivery> {
    SENT.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

fn hooks() -> Hooks {
    Hooks {
        read: || ICONS.with(|i| i.borrow().clone()),
        deliver: |d| SENT.with(|s| s.borrow_mut().push(d.clone())),
        enabled: || ENABLED.with(|e| e.get()),
        now_ms: || CLOCK.with(|c| c.get()),
        double_click_ms: || 500,
    }
}

/// Half an em per character, no GDI.
fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
    (
        s.chars().count() as i32 * style.px as i32 / 2 + 4,
        style.px as i32 + 5,
    )
}

fn work() -> Rect {
    Rect {
        left: -1920,
        top: 37,
        right: 0,
        bottom: 1080 - 85,
    }
}

fn popover(icons: Vec<IconView>) -> Tray {
    system(icons);
    let anchor = Anchor::BelowCentred(Rect {
        left: -400,
        top: 5,
        right: -370,
        bottom: 32,
    });
    Tray::with(anchor, work(), 96, hooks(), fixed_measure)
}

fn at(t: &Tray, i: usize) -> (i32, i32) {
    t.anchor_of(i)
}

/// A click as the host sees it: the reply, and when it closes the popover, the close (which posts the callbacks).
fn click(t: &mut Tray, i: usize, primary: bool) -> Reply {
    let (x, y) = at(t, i);
    t.event(Event::MouseDown { x, y, primary });
    let r = t.event(Event::MouseUp { x, y, primary });
    if r.close {
        t.closed(CloseReason::Content);
    }
    r
}

/// A key as the host sees it, like [`click`].
fn key(t: &mut Tray, vk: u32) -> Reply {
    let r = t.event(Event::Key(vk));
    if r.close {
        t.closed(CloseReason::Content);
    }
    r
}

fn three() -> Vec<IconView> {
    vec![view(1, 0, false), view(2, 4, false), view(3, 4, true)]
}

#[test]
fn the_grid_has_six_columns_up_to_eighteen_icons_then_eight() {
    assert_eq!(
        [
            columns(0),
            columns(1),
            columns(4),
            columns(6),
            columns(7),
            columns(18)
        ],
        [1, 1, 4, 6, 6, 6]
    );
    assert_eq!([columns(19), columns(30), columns(64)], [8, 8, 8]);
    let l = Layout::new(96, 20, 100);
    assert_eq!((l.cols, l.cells.len()), (8, 20));
    assert_eq!(
        l.cells[8].y,
        l.cells[0].y + CELL,
        "the ninth icon starts the second row"
    );
    assert_eq!(l.cells[8].x, l.cells[0].x);
}

#[test]
fn the_layout_stacks_header_separator_and_rows_without_gaps_and_scales() {
    for count in [1usize, 5, 6, 7, 18, 19, 64] {
        let one = Layout::new(96, count, 100);
        let two = Layout::new(192, count, 200);
        assert_eq!(
            (two.w, two.h),
            (2 * one.w, 2 * one.h),
            "{count} icons scale with the dpi"
        );
        assert_eq!(one.header.y + one.header.h, one.separator.y);
        assert_eq!(one.separator.y + one.separator.h, one.cells[0].y);
        let rows = count.div_ceil(one.cols) as i32;
        assert_eq!(one.h, one.cells[0].y + rows * CELL + 6);
        assert!(one.w >= MIN_W);
        for c in &one.cells {
            assert!(
                c.x >= 6 && c.x + c.w <= one.w - 6,
                "{count}: {c:?} inside the glass"
            );
        }
        // The grid is centred under the header.
        let first = one.cells[0].x - 6;
        let last = one.w - 6 - (one.cells[one.cols - 1].x + CELL);
        assert!((first - last).abs() <= 1, "{count}: {first} / {last}");
    }
}

#[test]
fn more_icons_than_the_cap_are_not_laid_out() {
    let l = Layout::new(96, MAX_SHOWN + 30, 100);
    assert_eq!(l.cells.len(), MAX_SHOWN);
}

#[test]
fn a_point_finds_its_icon_and_the_gaps_find_none() {
    let l = Layout::new(96, 5, 100);
    for (i, c) in l.cells.iter().enumerate() {
        let [x, y] = c.centre();
        assert_eq!(l.icon_at(x as i32, y as i32), Some(i));
        assert_eq!(
            l.icon_at(c.x, c.y),
            Some(i),
            "the top-left corner is inside"
        );
        assert_eq!(
            l.icon_at(c.x + c.w, c.y),
            if i + 1 < 5 { Some(i + 1) } else { None },
            "the far edge is the next cell's"
        );
    }
    assert_eq!(l.icon_at(0, 0), None);
    assert_eq!(
        l.icon_at(l.header.x + 2, l.header.y + 2),
        None,
        "the header is no icon"
    );
    let [px, py] = l.pin.centre();
    assert_eq!(
        l.icon_at(px as i32, py as i32),
        None,
        "the pin button is not an icon"
    );
}

#[test]
fn the_pin_button_ends_the_header_and_leaves_the_text_room() {
    for dpi in [96, 144, 192] {
        let l = Layout::new(dpi, 3, 140);
        assert_eq!(l.pin.x + l.pin.w, l.header.x + l.header.w, "flush right");
        assert_eq!(l.pin.w, px(super::super::PIN_BTN, dpi));
        assert!(l.pin.y >= l.header.y && l.pin.y + l.pin.h <= l.header.y + l.header.h);
        let text_x = l.header.x + px(style::ROW_PAD_X, dpi);
        assert!(
            text_x + 140 <= l.pin.x || l.w >= px(style::MAX_WIDTH, dpi) || dpi != 96,
            "the resting text fits before the pin"
        );
    }
    // A long resting text widens the popover, up to the menus' widest.
    assert!(Layout::new(96, 2, 300).w > MIN_W);
    assert_eq!(Layout::new(96, 2, 9000).w, style::MAX_WIDTH);
}

#[test]
fn it_opens_centred_under_its_anchor_inside_the_work_area_of_its_monitor() {
    let mut t = popover(three());
    let plans = t.plan();
    assert_eq!((plans.len(), plans[0].glass), (1, t.glass));
    assert_eq!(
        (t.glass.width(), t.glass.height()),
        (t.layout.w, t.layout.h)
    );
    assert!(
        t.glass.left >= work().left && t.glass.right <= work().right,
        "on the monitor left of the primary: {:?}",
        t.glass
    );
    assert_eq!(t.glass.top, 32 + style::ANCHOR_GAP);
    assert_eq!(t.max_levels(), 1);
    assert_eq!(t.id(), "tray");
    // Centred on the chevron when there is room.
    let wide = Tray::with(
        Anchor::BelowCentred(Rect {
            left: -1000,
            top: 5,
            right: -970,
            bottom: 32,
        }),
        work(),
        96,
        hooks(),
        fixed_measure,
    );
    assert_eq!(wide.glass.left + wide.glass.right, -1000 + -970);
}

#[test]
fn entering_an_icon_sends_one_mouse_move_with_the_screen_point_of_the_icon() {
    let mut t = popover(three());
    let (x, y) = at(&t, 0);
    let r = t.event(Event::MouseMove { x, y });
    assert!(r.redraw);
    assert_eq!(
        r.timer,
        TimerRequest::Cancel,
        "a version 0 icon has no pop-up"
    );
    let d = sent();
    assert_eq!(d.len(), 1);
    assert_eq!(
        (d[0].hwnd, d[0].pid, d[0].events.clone(), d[0].anchor),
        (0x101, 4001, vec![WM_MOUSEMOVE], (x, y))
    );
    assert!(
        x < 0,
        "a negative screen coordinate stays negative: the encoding handles it"
    );
    // The same icon again: nothing is sent.
    assert_eq!(t.event(Event::MouseMove { x: x + 1, y }), Reply::IDLE);
    assert!(sent().is_empty());
    assert_eq!(t.header_text(), "App 1 \u{b7} second line");
}

#[test]
fn a_version_4_icon_that_draws_its_own_tip_gets_a_dwell_timer_then_popup_open_and_popup_close() {
    let mut t = popover(three());
    let (x, y) = at(&t, 1);
    let r = t.event(Event::MouseMove { x, y });
    assert_eq!(r.timer, TimerRequest::Arm(HOVER_DWELL_MS));
    assert_eq!(sent()[0].events, [WM_MOUSEMOVE]);
    t.event(Event::Timer);
    let d = sent();
    assert_eq!(
        (d.len(), d[0].events.clone(), d[0].version),
        (1, vec![NIN_POPUPOPEN], 4)
    );
    // The timer again does not send it twice.
    t.event(Event::Timer);
    assert!(sent().is_empty());
    // Leaving the icon takes the pop-up down.
    let off = t.event(Event::MouseMove {
        x: t.glass.left + 1,
        y: t.glass.top + 1,
    });
    assert_eq!(off.timer, TimerRequest::Cancel);
    let d = sent();
    assert_eq!(
        (d.len(), d[0].events.clone(), d[0].uid),
        (1, vec![NIN_POPUPCLOSE], 2)
    );
}

#[test]
fn a_version_4_icon_with_the_standard_tooltip_or_an_older_one_never_gets_popup_events() {
    let mut t = popover(three());
    for i in [0usize, 2] {
        let (x, y) = at(&t, i);
        let r = t.event(Event::MouseMove { x, y });
        assert_eq!(r.timer, TimerRequest::Cancel, "icon {i}");
        t.event(Event::Timer);
    }
    let events: Vec<u32> = sent().into_iter().flat_map(|d| d.events).collect();
    assert_eq!(events, [WM_MOUSEMOVE, WM_MOUSEMOVE]);
}

#[test]
fn closing_the_popover_takes_down_a_popup_that_is_open() {
    let mut t = popover(three());
    let (x, y) = at(&t, 1);
    t.event(Event::MouseMove { x, y });
    t.event(Event::Timer);
    sent();
    t.closed(CloseReason::Dismissed);
    assert_eq!(
        sent().iter().map(|d| d.events.clone()).collect::<Vec<_>>(),
        [vec![NIN_POPUPCLOSE]]
    );
    t.closed(CloseReason::Dismissed);
    assert!(sent().is_empty(), "once");
}

#[test]
fn a_left_click_sends_the_version_s_events_and_closes_the_popover() {
    let mut t = popover(three());
    let r = click(&mut t, 0, true);
    assert!(r.close);
    let d = sent();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
    assert_eq!(
        d[0].messages(),
        [
            (0x401, 1, WM_LBUTTONDOWN as isize),
            (0x401, 1, WM_LBUTTONUP as isize)
        ]
    );
    let mut t = popover(three());
    click(&mut t, 1, true);
    // Version 4: the mouse messages (version 4 encoding), then the documented event.
    let d = sent();
    assert_eq!(d[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT]);
    let ids: Vec<(isize, isize)> = d[0]
        .messages()
        .iter()
        .map(|(_, _, lp)| (lp & 0xFFFF, (lp >> 16) & 0xFFFF))
        .collect();
    assert_eq!(
        ids,
        [
            (WM_LBUTTONDOWN as isize, 2),
            (WM_LBUTTONUP as isize, 2),
            (NIN_SELECT as isize, 2)
        ],
        "every event carries the id"
    );
}

#[test]
fn a_right_click_sends_the_button_events_or_the_context_menu_event() {
    let mut t = popover(three());
    assert!(click(&mut t, 0, false).close);
    assert_eq!(sent()[0].events, [WM_RBUTTONDOWN, WM_RBUTTONUP]);
    let mut t = popover(three());
    click(&mut t, 2, false);
    let d = sent();
    assert_eq!(d[0].events, [WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU]);
    let (_, wp, lp) = d[0].messages()[2];
    assert_eq!(
        (lp & 0xFFFF, (lp >> 16) & 0xFFFF),
        (WM_CONTEXTMENU as isize, 3),
        "event and id"
    );
    assert_eq!(
        (wp & 0xFFFF) as u16 as i16 as i32,
        d[0].anchor.0,
        "the anchor is negative on this monitor and survives the packing"
    );
}

#[test]
fn a_click_posts_from_the_close_after_the_host_was_told_not_to_give_the_foreground_back() {
    let mut t = popover(three());
    assert!(!t.gives_foreground(), "nothing was picked");
    let (x, y) = at(&t, 1);
    t.event(Event::MouseDown {
        x,
        y,
        primary: false,
    });
    let r = t.event(Event::MouseUp {
        x,
        y,
        primary: false,
    });
    // The pick asks the host to close and not to restore the foreground; nothing is posted yet.
    assert!(r.close);
    assert!(
        t.gives_foreground(),
        "the app opens its menu: the host must not hand the foreground back"
    );
    assert!(
        sent().is_empty(),
        "the callbacks wait for the close: grant and posts come after it"
    );
    t.closed(CloseReason::Content);
    let d = sent();
    assert_eq!(
        (d.len(), d[0].events.clone()),
        (1, vec![WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU])
    );
    assert!(
        d[0].wants_foreground() && d[0].pid == 4002,
        "so the delivery grants the app's process first"
    );
    assert!(!t.gives_foreground(), "once posted there is nothing left");
    // Closing again (or for another reason) posts nothing twice.
    t.closed(CloseReason::Dismissed);
    assert!(sent().is_empty());
    // A popover dismissed without a pick gives the foreground back as it always did.
    assert!(!popover(three()).gives_foreground());
}

#[test]
fn a_second_left_click_on_the_same_icon_within_the_double_click_time_is_a_double_click() {
    let mut t = popover(three());
    click(&mut t, 0, true);
    assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
    CLOCK.with(|c| c.set(10_300));
    click(&mut t, 0, true);
    assert_eq!(sent()[0].events, [WM_LBUTTONDBLCLK, WM_LBUTTONUP]);
    // Too late, or another icon, or the other button: a single click.
    CLOCK.with(|c| c.set(10_300 + 600));
    click(&mut t, 0, true);
    assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
    CLOCK.with(|c| c.set(10_900 + 100));
    click(&mut t, 1, true);
    assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT]);
    // A version 4 icon gets the double click message too, and `NIN_SELECT` once per double click (the first click sent it).
    CLOCK.with(|c| c.set(11_000 + 100));
    click(&mut t, 1, true);
    assert_eq!(sent()[0].events, [WM_LBUTTONDBLCLK, WM_LBUTTONUP]);
    // The clock wrapping around is no double click.
    let mut w = popover(three());
    CLOCK.with(|c| c.set(u32::MAX - 100));
    click(&mut w, 0, true);
    sent();
    CLOCK.with(|c| c.set(50));
    click(&mut w, 0, true);
    assert_eq!(
        sent()[0].events,
        [WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        "151 ms apart across the wrap"
    );
    let mut right = popover(three());
    click(&mut right, 0, true);
    sent();
    click(&mut right, 0, false);
    assert_eq!(sent()[0].events, [WM_RBUTTONDOWN, WM_RBUTTONUP]);
}

#[test]
fn a_press_alone_a_release_elsewhere_or_with_another_button_is_not_a_click() {
    let mut t = popover(three());
    let (x, y) = at(&t, 0);
    assert!(
        t.event(Event::MouseDown {
            x,
            y,
            primary: true
        })
        .redraw
    );
    assert!(sent().is_empty(), "the click is the release");
    let (x1, y1) = at(&t, 1);
    let r = t.event(Event::MouseUp {
        x: x1,
        y: y1,
        primary: true,
    });
    assert!(
        !r.close && r.redraw,
        "released on another icon: the plate goes back"
    );
    t.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(
        !t.event(Event::MouseUp {
            x,
            y,
            primary: false
        })
        .close,
        "the other button's release"
    );
    assert!(
        !t.event(Event::MouseUp {
            x,
            y,
            primary: true
        })
        .close,
        "a release with no press"
    );
    assert!(sent().is_empty());
    t.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(t.event(Event::CaptureLost).redraw && t.pressed.is_none());
    assert!(!t.event(Event::CaptureLost).redraw);
}

#[test]
fn the_keys_walk_the_grid_select_and_open_the_menu() {
    let mut t = popover(
        (1..=8)
            .map(|u| view(u, 0, false))
            .chain([view(9, 4, false)])
            .collect(),
    );
    assert_eq!(t.layout.cols, 6);
    assert!(
        !t.event(Event::Key(VK_RETURN)).close,
        "nothing has the focus"
    );
    assert!(t.event(Event::Key(VK_TAB)).redraw);
    assert_eq!(t.focus, Some(0));
    t.event(Event::Key(VK_RIGHT));
    t.event(Event::Key(VK_DOWN));
    assert_eq!(t.focus, Some(7), "down keeps the column: 1 + 6");
    t.event(Event::Key(VK_UP));
    assert_eq!(t.focus, Some(1));
    t.event(Event::Key(VK_UP));
    assert_eq!(t.focus, Some(1), "the top row has nothing above");
    t.event(Event::Key(VK_LEFT));
    t.event(Event::Key(VK_LEFT));
    assert_eq!(t.focus, Some(0));
    t.event(Event::Key(VK_END));
    assert_eq!(t.focus, Some(8));
    t.event(Event::Key(VK_DOWN));
    assert_eq!(t.focus, Some(8));
    t.event(Event::Key(VK_HOME));
    assert_eq!(t.focus, Some(0));
    // Enter selects: left click events for an old icon, NIN_KEYSELECT for a version 4 one.
    assert!(key(&mut t, VK_RETURN).close);
    assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
    t.event(Event::Key(VK_END));
    assert!(key(&mut t, VK_SPACE).close);
    assert_eq!(sent()[0].events, [NIN_KEYSELECT]);
    t.event(Event::Key(VK_HOME));
    assert!(key(&mut t, VK_APPS).close);
    assert_eq!(sent()[0].events, [WM_RBUTTONDOWN, WM_RBUTTONUP]);
    t.event(Event::Key(VK_END));
    key(&mut t, VK_APPS);
    assert_eq!(
        sent()[0].events,
        [WM_CONTEXTMENU],
        "a key is no mouse: no button messages for a version 4 icon"
    );
    assert!(t.event(Event::Key(VK_ESCAPE)).close);
    let other = t.event(Event::Key(0x41));
    assert!(!other.close && !other.redraw);
}

#[test]
fn the_icon_under_the_pointer_or_focus_decides_the_header_text() {
    let mut t = popover(three());
    assert_eq!(t.header_text(), HEADER_HINT);
    t.event(Event::Key(VK_TAB));
    assert_eq!(t.header_text(), tip_line(&t.icons[0].tip));
    assert_eq!(tip_line("  Volume\r\n  Muted \n\n"), "Volume \u{b7} Muted");
    assert_eq!(tip_line(""), UNTITLED);
    assert_eq!(tip_line("   \n "), UNTITLED);
}

#[test]
fn a_change_outside_is_read_the_size_follows_and_the_hover_follows_its_icon() {
    let mut t = popover(three());
    assert_eq!(t.external_changed(), Reply::IDLE, "nothing changed");
    let (x, y) = at(&t, 1);
    t.event(Event::MouseMove { x, y });
    sent();
    let size = (t.layout.w, t.layout.h);
    // The first icon went away: the hovered one is the first now.
    ICONS.with(|i| {
        i.borrow_mut().remove(0);
    });
    let r = t.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!((t.icons.len(), t.hover), (2, Some(0)));
    assert_eq!(
        (t.layout.w, t.layout.h),
        size,
        "two icons fit the same grid"
    );
    // Many more: the glass grows and is placed again.
    ICONS.with(|i| *i.borrow_mut() = (1..=20).map(|u| view(u, 0, false)).collect());
    assert!(t.external_changed().redraw);
    assert!(t.layout.h > size.1);
    assert_eq!(
        (t.glass.width(), t.glass.height()),
        (t.layout.w, t.layout.h)
    );
    assert_eq!(t.glass.top, 32 + style::ANCHOR_GAP);
    // A tip that changed redraws; the same list does not.
    ICONS.with(|i| i.borrow_mut()[0].tip = "new tip".into());
    assert!(t.external_changed().redraw);
    assert_eq!(t.external_changed(), Reply::IDLE);
}

#[test]
fn the_popover_closes_when_the_last_icon_goes_or_the_host_is_turned_off() {
    let mut t = popover(three());
    ICONS.with(|i| i.borrow_mut().clear());
    assert!(t.external_changed().close);
    let mut t = popover(three());
    ENABLED.with(|e| e.set(false));
    assert!(t.external_changed().close, "top_bar.tray went off");
}

#[test]
fn a_pinned_popover_stays_open_when_an_icon_is_clicked_and_the_app_is_still_told() {
    let t = popover(three());
    let pin_at = {
        let [x, y] = t.layout.pin.centre();
        (t.glass.left + x as i32, t.glass.top + y as i32)
    };
    let icon_at = at(&t, 0);
    let mut p = super::super::pin::Pin::new(t, false);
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
    assert!(sent().is_empty(), "the pin is not an icon");
    p.event(Event::MouseDown {
        x: icon_at.0,
        y: icon_at.1,
        primary: true,
    });
    let r = p.event(Event::MouseUp {
        x: icon_at.0,
        y: icon_at.1,
        primary: true,
    });
    assert!(!r.close, "pinned: a pick leaves the popover open");
    assert_eq!(sent()[0].events, [WM_LBUTTONDOWN, WM_LBUTTONUP]);
    // The last icon going away still closes it.
    ICONS.with(|i| i.borrow_mut().clear());
    assert!(p.external_changed().close);
}

#[test]
fn an_icon_without_a_picture_is_still_an_icon_and_a_dead_pointer_position_is_none() {
    let mut v = view(1, 0, false);
    v.image = None;
    let mut t = popover(vec![v]);
    assert_eq!(t.layout.cells.len(), 1);
    let (x, y) = at(&t, 0);
    t.event(Event::MouseMove { x, y });
    assert_eq!(sent().len(), 1);
    // The pointer leaving the popover altogether (the host reports a far point).
    let r = t.event(Event::MouseMove {
        x: -100_000,
        y: -100_000,
    });
    assert!(r.redraw && t.hover.is_none());
}
