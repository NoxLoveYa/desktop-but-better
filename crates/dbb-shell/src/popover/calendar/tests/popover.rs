use super::*;
use std::cell::Cell as StdCell;

thread_local! {
    static TODAY: StdCell<Date> = const { StdCell::new(Date { year: 2026, month: 12, day: 5 }) };
    static MS: StdCell<u32> = const { StdCell::new(1000) };
}

fn fixed_now() -> Now {
    Now {
        today: TODAY.with(StdCell::get),
        ms_to_midnight: MS.with(StdCell::get),
    }
}

fn work() -> Rect {
    Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 1080 - 85,
    }
}

fn clock_anchor() -> Anchor {
    Anchor::Below(Rect {
        left: 1700,
        top: 5,
        right: 1820,
        bottom: 32,
    })
}

fn calendar() -> Calendar {
    TODAY.with(|t| t.set(d(2026, 12, 5)));
    MS.with(|t| t.set(1000));
    Calendar::with(
        clock_anchor(),
        work(),
        96,
        Some("en-GB"),
        fixed_now,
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

/// The centre of `t` on the screen.
fn centre(c: &Calendar, t: Target) -> (i32, i32) {
    let [x, y] = c.layout.rect(t).centre();
    (c.glass.left + x as i32, c.glass.top + y as i32)
}

fn click(c: &mut Calendar, t: Target) -> Reply {
    let (x, y) = centre(c, t);
    c.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    c.event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

#[test]
fn it_opens_on_todays_month_in_the_locales_week_under_the_clock() {
    let c = calendar();
    assert_eq!(c.state.shown, m(2026, 12));
    assert_eq!(c.state.first_weekday, 1, "en-GB: Monday");
    assert_eq!(c.names, ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]);
    assert_eq!(c.max_levels(), 1);
    // Under the clock, pushed in at the right edge of the work area.
    assert_eq!(c.glass.top, 32 + style::ANCHOR_GAP);
    assert_eq!(c.glass.right, 1920);
    assert_eq!(
        (c.glass.width(), c.glass.height()),
        (c.layout.w, c.layout.h)
    );
}

#[test]
fn the_plan_is_one_glass_with_the_menus_radius_and_film() {
    let mut c = calendar();
    let plans = c.plan();
    assert_eq!(plans.len(), 1);
    assert_eq!(
        (plans[0].glass, plans[0].radius, plans[0].margin),
        (c.glass, style::RADIUS, style::MARGIN)
    );
}

#[test]
fn the_buttons_and_the_keys_change_the_month() {
    let mut c = calendar();
    assert!(click(&mut c, Target::Next).redraw);
    assert_eq!(c.state.shown, m(2027, 1));
    assert!(click(&mut c, Target::Prev).redraw && click(&mut c, Target::Prev).redraw);
    assert_eq!(c.state.shown, m(2026, 11));
    for (vk, month) in [
        (VK_RIGHT, m(2026, 12)),
        (VK_NEXT, m(2027, 1)),
        (VK_DOWN, m(2027, 2)),
        (VK_LEFT, m(2027, 1)),
        (VK_PRIOR, m(2026, 12)),
        (VK_UP, m(2026, 11)),
    ] {
        let r = c.event(Event::Key(vk));
        assert!(r.redraw && !r.close, "{vk:#x}");
        assert_eq!(c.state.shown, month, "{vk:#x}");
    }
    assert!(
        !c.event(Event::Key(0x41)).redraw,
        "another key does nothing"
    );
}

#[test]
fn a_click_on_the_pin_button_pins_and_a_click_on_next_still_changes_the_month() {
    let c = calendar();
    let at = |c: &Calendar, r: IRect| (c.glass.left + r.x + r.w / 2, c.glass.top + r.y + r.h / 2);
    let (pin_at, next_at) = (at(&c, c.layout.pin), at(&c, c.layout.rect(Target::Next)));
    let mut p = super::super::super::pin::Pin::new(c, false);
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
    p.event(Event::MouseDown {
        x: next_at.0,
        y: next_at.1,
        primary: true,
    });
    assert!(
        p.event(Event::MouseUp {
            x: next_at.0,
            y: next_at.1,
            primary: true
        })
        .redraw
    );
    assert_eq!(
        p.take_pin_request(),
        None,
        "next is the calendar's own button"
    );
    // The calendar keeps its midnight timer while pinned, and the pin forwards it.
    assert!(matches!(p.opened(), TimerRequest::Arm(_)));
}

#[test]
fn today_returns_by_title_home_or_t_and_the_title_is_no_button_on_todays_month() {
    let mut c = calendar();
    // On today's month the title is not a target: no hover plate, no click.
    let (x, y) = centre(&c, Target::Title);
    assert!(!c.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(c.hover, None);
    assert!(!click(&mut c, Target::Title).redraw);
    // Away from it, the title is a button.
    c.event(Event::Key(VK_RIGHT));
    c.event(Event::Key(VK_RIGHT));
    assert!(c.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(c.hover, Some(Target::Title));
    assert!(click(&mut c, Target::Title).redraw);
    assert_eq!(c.state.shown, m(2026, 12));
    c.event(Event::Key(VK_LEFT));
    assert!(c.event(Event::Key(VK_HOME)).redraw);
    assert_eq!(c.state.shown, m(2026, 12));
    c.event(Event::Key(VK_LEFT));
    assert!(c.event(Event::Char('t')).redraw);
    assert_eq!(c.state.shown, m(2026, 12));
    assert!(!c.event(Event::Char('T')).redraw, "already there");
    assert!(!c.event(Event::Char('x')).redraw);
}

#[test]
fn a_click_needs_the_press_and_the_release_on_the_same_button() {
    let mut c = calendar();
    let (px_, py_) = centre(&c, Target::Prev);
    let (nx, ny) = centre(&c, Target::Next);
    c.event(Event::MouseDown {
        x: px_,
        y: py_,
        primary: true,
    });
    let r = c.event(Event::MouseUp {
        x: nx,
        y: ny,
        primary: true,
    });
    assert!(
        r.redraw,
        "released on another button: only the pressed plate goes"
    );
    assert_eq!(c.state.shown, m(2026, 12), "no click");
    assert!(
        !c.event(Event::MouseUp {
            x: px_,
            y: py_,
            primary: true
        })
        .redraw,
        "no press, no click"
    );
    c.event(Event::MouseDown {
        x: px_,
        y: py_,
        primary: false,
    });
    assert!(
        !c.event(Event::MouseUp {
            x: px_,
            y: py_,
            primary: false
        })
        .redraw,
        "only the primary button clicks"
    );
    assert_eq!(c.state.shown, m(2026, 12));
    // The pressed plate never stays: the other button's release and a lost capture both clear it.
    c.event(Event::MouseDown {
        x: px_,
        y: py_,
        primary: true,
    });
    assert!(
        c.event(Event::MouseUp {
            x: px_,
            y: py_,
            primary: false
        })
        .redraw
    );
    assert_eq!(
        (c.pressed, c.state.shown),
        (None, m(2026, 12)),
        "the other button does not click"
    );
    c.event(Event::MouseDown {
        x: px_,
        y: py_,
        primary: true,
    });
    assert!(c.event(Event::CaptureLost).redraw);
    assert_eq!(c.pressed, None);
    assert!(!c.event(Event::CaptureLost).redraw);
}

#[test]
fn hover_follows_the_pointer_and_leaving_clears_it() {
    let mut c = calendar();
    let (x, y) = centre(&c, Target::Next);
    assert!(c.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(c.hover, Some(Target::Next));
    assert!(
        !c.event(Event::MouseMove { x, y }).redraw,
        "the same button again"
    );
    assert!(
        c.event(Event::MouseMove {
            x: c.glass.left + 3,
            y: c.glass.bottom - 3
        })
        .redraw
    );
    assert_eq!(c.hover, None);
}

#[test]
fn a_day_cell_lights_under_the_pointer_and_does_nothing_when_clicked() {
    let mut c = calendar();
    let target = |row: usize, col: usize| Target::Day(row, col);
    // The centre of every cell of the grid is its own target; the plate sits inside the cell.
    for row in 0..ROWS {
        for col in 0..COLS {
            let cell = c.layout.cell(row, col);
            let [cx, cy] = cell.centre();
            assert_eq!(
                c.layout.target_at(cx as i32, cy as i32),
                Some(target(row, col)),
                "{row},{col}"
            );
            let plate = c.layout.rect(target(row, col));
            assert!(
                plate.x > cell.x
                    && plate.y > cell.y
                    && plate.x + plate.w < cell.x + cell.w
                    && plate.y + plate.h < cell.y + cell.h
            );
        }
    }
    // Around the grid there is no day.
    let l = c.layout;
    assert_eq!(
        l.target_at(l.pad_x - 1, l.grid_y + 5),
        None,
        "left of the grid"
    );
    assert_eq!(
        l.target_at(l.w - l.pad_x, l.grid_y + 5),
        None,
        "right of the grid"
    );
    assert_eq!(
        l.target_at(l.pad_x + 5, l.grid_y - 1),
        None,
        "the weekday names are no target"
    );
    assert_eq!(
        l.target_at(l.pad_x + 5, l.grid_y + ROWS as i32 * l.row_h),
        None,
        "below the grid"
    );
    // Hover, press, release: lights and stays the hover plate (a day does nothing, so it never goes "pressed"); the
    // month does not move.
    let (x, y) = {
        let [cx, cy] = l.cell(2, 3).centre();
        (c.glass.left + cx as i32, c.glass.top + cy as i32)
    };
    assert!(c.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(c.hover, Some(target(2, 3)));
    assert!(
        !c.event(Event::MouseDown {
            x,
            y,
            primary: true
        })
        .redraw,
        "no pressed colour on a day"
    );
    assert_eq!(c.pressed, None);
    assert!(
        !c.event(Event::MouseUp {
            x,
            y,
            primary: true
        })
        .redraw
    );
    assert_eq!((c.pressed, c.state.shown), (None, m(2026, 12)));
    // The buttons keep their own boxes where they overlap nothing of the grid.
    assert_eq!(
        l.target_at(l.rect(Target::Next).x + 1, l.rect(Target::Next).y + 1),
        Some(Target::Next)
    );
}

#[test]
fn the_popover_is_centred_under_the_clock_and_pushed_into_the_work_area() {
    let item = Rect {
        left: 900,
        top: 5,
        right: 1020,
        bottom: 32,
    };
    TODAY.with(|t| t.set(d(2026, 12, 5)));
    let c = Calendar::with(
        Anchor::BelowCentred(item),
        work(),
        96,
        Some("en-GB"),
        fixed_now,
        fixed_measure,
    );
    assert_eq!(
        c.glass.left + c.glass.right,
        item.left + item.right,
        "centred on the clock"
    );
    assert_eq!(c.glass.top, 32 + style::ANCHOR_GAP);
    let edge = Calendar::with(
        Anchor::BelowCentred(Rect {
            left: 1880,
            top: 5,
            right: 1916,
            bottom: 32,
        }),
        work(),
        96,
        Some("en-GB"),
        fixed_now,
        fixed_measure,
    );
    assert_eq!(edge.glass.right, 1920);
}

#[test]
fn escape_closes_and_nothing_else_does() {
    let mut c = calendar();
    assert!(c.event(Event::Key(VK_ESCAPE)).close);
    let mut c = calendar();
    for e in [
        Event::Key(VK_LEFT),
        Event::Char('q'),
        Event::Timer,
        Event::MouseMove { x: 0, y: 0 },
    ] {
        assert!(!c.event(e).close, "{e:?}");
    }
}

#[test]
fn the_timer_is_armed_for_midnight_when_the_popover_opens_and_after_every_tick() {
    let mut c = calendar();
    MS.with(|t| t.set(4_000_000));
    assert_eq!(c.opened(), TimerRequest::Arm(4_000_000));
    // Events other than the timer leave it alone.
    assert_eq!(c.event(Event::Key(VK_RIGHT)).timer, TimerRequest::Keep);
    assert_eq!(
        c.event(Event::MouseMove { x: 0, y: 0 }).timer,
        TimerRequest::Keep
    );
    // Midnight: the date moves on, the view follows (it was on the current month), and the timer is armed again.
    c.event(Event::Key(VK_LEFT)); // back on today's month
    MS.with(|t| t.set(86_400_050));
    TODAY.with(|t| t.set(d(2027, 1, 1)));
    let r = c.event(Event::Timer);
    assert!(r.redraw, "the highlight moved");
    assert_eq!(r.timer, TimerRequest::Arm(86_400_050));
    assert_eq!(c.state.today, d(2027, 1, 1));
    assert_eq!(c.state.shown, m(2027, 1));
}

#[test]
fn a_timer_that_fires_early_changes_nothing_and_arms_again() {
    let mut c = calendar();
    MS.with(|t| t.set(300));
    let r = c.event(Event::Timer);
    assert!(!r.redraw);
    assert_eq!(r.timer, TimerRequest::Arm(300));
}

#[test]
fn a_late_timer_is_made_up_by_the_next_key_or_click() {
    let mut c = calendar();
    TODAY.with(|t| t.set(d(2026, 12, 6)));
    assert!(
        !c.event(Event::MouseMove { x: 0, y: 0 }).redraw,
        "pointer moves do not read the clock"
    );
    assert_eq!(c.state.today, d(2026, 12, 5));
    assert!(
        c.event(Event::Key(VK_ESCAPE + 1)).redraw,
        "any other event does"
    );
    assert_eq!(c.state.today, d(2026, 12, 6));
}

#[test]
fn a_time_change_moves_today_and_arms_the_timer_for_the_new_midnight() {
    let mut c = calendar();
    let r = c.time_changed();
    assert!(!r.redraw, "same day");
    assert_eq!(r.timer, TimerRequest::Arm(1000));
    TODAY.with(|t| t.set(d(2027, 1, 1)));
    MS.with(|t| t.set(7_000));
    let r = c.time_changed();
    assert!(r.redraw && !r.close);
    assert_eq!(r.timer, TimerRequest::Arm(7_000));
    assert_eq!((c.state.today, c.state.shown), (d(2027, 1, 1), m(2027, 1)));
}

#[test]
fn a_label_is_measured_once_per_text_and_style() {
    thread_local! {
        static CALLS: StdCell<u32> = const { StdCell::new(0) };
    }
    fn counting(s: &str, style: &TextStyle) -> (i32, i32) {
        CALLS.with(|c| c.set(c.get() + 1));
        fixed_measure(s, style)
    }
    let mut c = calendar();
    c.measure = counting;
    CALLS.with(|n| n.set(0));
    let style = TextStyle::regular(13);
    assert_eq!(c.size_of("15", &style), fixed_measure("15", &style));
    assert_eq!(c.size_of("15", &style), fixed_measure("15", &style));
    assert_eq!(CALLS.with(StdCell::get), 1);
    c.size_of("15", &TextStyle::semibold(13));
    c.size_of("16", &style);
    assert_eq!(
        CALLS.with(StdCell::get),
        3,
        "another style or text is another label"
    );
}

#[test]
fn the_title_follows_the_shown_month_in_the_locale() {
    let mut c = calendar();
    assert_eq!(c.title_text(), "December 2026");
    c.event(Event::Key(VK_RIGHT));
    assert_eq!(c.title_text(), "January 2027");
    assert_eq!(c.title.as_ref().map(|(mo, _)| *mo), Some(m(2027, 1)));
}
