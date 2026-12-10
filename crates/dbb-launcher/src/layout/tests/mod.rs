use super::*;
use crate::catalog::{Kind, Tile};
use crate::intent::{Intent, Target};
use crate::view::{Menu, MenuItem};

mod list;
mod note;

const WORK: RectI = RectI::new(0, 0, 1920, 1040);

fn row(section: Section) -> Row {
    Row {
        section,
        key: String::new(),
        kind: Kind::App,
        title: String::new(),
        detail: String::new(),
        icon: None,
        armed: false,
    }
}

fn tile(i: usize) -> Tile {
    Tile {
        key: format!("app:{i}"),
        name: format!("App {i}"),
        launch: Target::Path(String::new()),
        admin_path: None,
    }
}

/// A query view: a top hit, then `apps` app rows.
fn query_view(apps: usize) -> View {
    let mut rows = vec![row(Section::TopHit)];
    rows.extend((0..apps).map(|_| row(Section::Apps)));
    View {
        query: "q".into(),
        rows,
        ..View::default()
    }
}

fn empty_view(tiles: usize, recent: usize) -> View {
    View {
        tiles: (0..tiles).map(tile).collect(),
        rows: (0..recent).map(|_| row(Section::Recent)).collect(),
        ..View::default()
    }
}

fn menu_view(items: usize) -> View {
    let item = MenuItem {
        label: String::new(),
        intent: Intent::WindowsStart,
        enabled: true,
    };
    let menu = Menu {
        anchor: Focus::Field,
        items: vec![item; items],
        selected: None,
    };
    View {
        menu: Some(menu),
        ..query_view(3)
    }
}

fn s(design: i32, dpi: u32) -> i32 {
    scale(design, dpi)
}

fn work_for(dpi: u32) -> RectI {
    RectI::new(0, 0, 1920 * dpi as i32 / 96, 1040 * dpi as i32 / 96)
}

#[test]
fn scale_rounds_to_the_nearest_pixel() {
    assert_eq!(scale(40, 96), 40);
    assert_eq!(scale(40, 144), 60);
    assert_eq!(scale(40, 192), 80);
    assert_eq!(scale(22, 120), 28, "27.5 rounds up");
    assert_eq!(scale(0, 144), 0);
}

#[test]
fn sizes_follow_the_dpi() {
    for dpi in [96, 144, 192] {
        let g = layout(&query_view(2), work_for(dpi), dpi);
        let a = g.row_rect(0).unwrap();
        let b = g.row_rect(1).unwrap();
        assert_eq!(g.glass().width(), s(GLASS_W, dpi), "glass width at {dpi}");
        assert_eq!(
            g.max_glass().height(),
            s(GLASS_MAX_H, dpi),
            "max glass height at {dpi}"
        );
        assert_eq!(g.field().height(), s(FIELD_H, dpi));
        assert_eq!(g.field().left, g.glass().left + s(PAD, dpi));
        assert_eq!(a.height(), s(TOP_HIT_H, dpi));
        assert_eq!(b.height(), s(ROW_H, dpi));
        assert_eq!(g.footer_rect(FooterItem::Power).width(), s(PLATE, dpi));
        assert_eq!(
            g.footer_rect(FooterItem::WindowsStart).height(),
            s(PLATE, dpi)
        );
        assert_eq!(g.window().width(), s(GLASS_W, dpi) + 2 * s(FILM, dpi));
    }
}

#[test]
fn design_sizes_at_96_dpi() {
    let g = layout(&query_view(2), WORK, 96);
    assert_eq!(g.glass().width(), 680);
    assert_eq!(g.field().height(), 52);
    assert_eq!(g.row_rect(0).unwrap().height(), 52);
    assert_eq!(g.row_rect(1).unwrap().height(), 40);
    // 12 + field 52 + top hit 52 + "Apps" header 24 + 2 rows of 40 + footer 48 + 12
    assert_eq!(g.glass().height(), 12 + 52 + 52 + 24 + 80 + 48 + 12);
    assert_eq!(g.window().width(), 680 + 88);
}

#[test]
fn glass_is_centred_and_at_18_percent() {
    let g = layout(&query_view(1), WORK, 96);
    assert_eq!(g.glass().left, (1920 - 680) / 2);
    assert_eq!(g.glass().top, (0.18f64 * 1040.0).round() as i32);
    let off = RectI::new(100, 50, 2020, 1090);
    let g = layout(&query_view(1), off, 96);
    assert_eq!(g.glass().left, 100 + (1920 - 680) / 2);
    assert_eq!(g.glass().top, 50 + 187);
}

#[test]
fn width_is_clamped_to_92_percent_of_the_work_area() {
    let work = RectI::new(0, 0, 600, 1000);
    let g = layout(&query_view(1), work, 96);
    assert_eq!(g.glass().width(), 552);
    assert_eq!(g.glass().left, 24);
    let g = layout(&query_view(1), RectI::new(0, 0, 739, 1000), 96);
    assert_eq!(g.glass().width(), 679, "92 % of 739 is 679");
}

#[test]
fn height_is_clamped_to_75_percent_of_the_work_area() {
    let work = RectI::new(0, 0, 1920, 600);
    let g = layout(&query_view(40), work, 96);
    assert_eq!(g.max_glass().height(), 450);
    assert_eq!(
        g.glass().height(),
        450,
        "a long list fills the maximum glass"
    );
}

#[test]
fn glass_bottom_stays_12_px_inside_the_work_area() {
    // 18 % of 100 is 18, the 75 px glass would end at 93; the margin wants 88 at most.
    let work = RectI::new(0, 40, 1920, 140);
    let g = layout(&query_view(40), work, 96);
    assert_eq!(g.max_glass().bottom, work.bottom - 12);
    assert!(g.max_glass().top >= work.top);
    for dpi in [96, 144, 192] {
        let work = work_for(dpi);
        let g = layout(&query_view(40), work, dpi);
        assert!(
            g.max_glass().bottom <= work.bottom - s(12, dpi),
            "dpi {dpi}"
        );
        assert!(g.max_glass().top >= work.top);
    }
}

#[test]
fn the_top_rule_is_kept_when_there_is_room() {
    let g = layout(&query_view(40), WORK, 96);
    assert_eq!(g.max_glass().top, 187);
    assert_eq!(g.max_glass().bottom, 187 + 600);
}

#[test]
fn window_and_max_glass_are_the_same_for_every_view() {
    let views = [
        View::default(),
        query_view(0),
        query_view(1),
        query_view(60),
        empty_view(0, 0),
        empty_view(18, 6),
        menu_view(7),
        View {
            hint: Some(Hint::NoResults),
            query: "zz".into(),
            ..View::default()
        },
        View {
            first_row: 9,
            ..query_view(30)
        },
    ];
    for dpi in [96, 120, 144, 192] {
        let work = work_for(dpi);
        let first = layout(&views[0], work, dpi);
        for v in &views {
            let g = layout(v, work, dpi);
            assert_eq!(g.window(), first.window(), "dpi {dpi}");
            assert_eq!(g.max_glass(), first.max_glass(), "dpi {dpi}");
            assert_eq!(g.glass().left, g.max_glass().left);
            assert_eq!(g.glass().top, g.max_glass().top);
            assert_eq!(g.glass().width(), g.max_glass().width());
            assert!(g.glass().height() <= g.max_glass().height());
        }
    }
}

#[test]
fn window_is_the_max_glass_plus_the_film() {
    let g = layout(&query_view(1), WORK, 144);
    let film = s(FILM, 144);
    assert_eq!(
        g.window(),
        RectI::new(
            g.max_glass().left - film,
            g.max_glass().top - film,
            g.max_glass().right + film,
            g.max_glass().bottom + film,
        )
    );
}

/// Views that differ as much as the panel's states do.
fn varied_views() -> [View; 4] {
    [
        View::default(),
        query_view(60),
        empty_view(18, 6),
        menu_view(7),
    ]
}

#[test]
fn the_window_is_cut_to_a_small_work_area_without_moving_the_glass() {
    // 1366 x 768 at 125 %: a 728 px work area; the film would end below it.
    let work = RectI::new(0, 0, 1366, 728);
    let g = layout(&query_view(40), work, 120);
    let (glass, film) = (g.max_glass(), s(FILM, 120));
    assert_eq!(
        g.window().bottom,
        work.bottom,
        "the film shrinks at the bottom"
    );
    assert!(glass.bottom + film > work.bottom, "the film was cut");
    assert_eq!(
        g.window().top,
        glass.top - film,
        "the free sides keep their film"
    );
    assert_eq!(
        (g.window().left, g.window().right),
        (glass.left - film, glass.right + film)
    );
    assert_eq!(glass.top, 131, "the glass keeps its 18 % top");
    assert_eq!(glass.height(), 546, "and its 75 % height");
    assert_eq!(glass.width(), s(GLASS_W, 120));
    for v in varied_views() {
        let other = layout(&v, work, 120);
        assert_eq!(other.window(), g.window(), "one window for every view");
        assert_eq!(other.max_glass(), glass);
    }
}

#[test]
fn the_window_is_cut_to_a_narrow_work_area_at_200_percent() {
    let work = RectI::new(0, 0, 1366, 700);
    let g = layout(&query_view(3), work, 192);
    let glass = g.max_glass();
    assert_eq!(
        (glass.left, glass.right),
        (55, 1311),
        "92 % of 1366, centred"
    );
    assert_eq!(
        g.window(),
        RectI::new(0, 126 - 88, 1366, 700),
        "film cut left, right and bottom"
    );
    for v in varied_views() {
        assert_eq!(layout(&v, work, 192).window(), g.window());
    }
    let off = RectI::new(100, 50, 1466, 750);
    let g = layout(&query_view(3), off, 192);
    assert_eq!((g.window().left, g.window().right), (100, 1466));
    assert_eq!(g.window().bottom, 750);
    assert!(g.window().top >= off.top);
}

#[test]
fn the_window_holds_the_glass_and_stays_in_the_work_area_for_every_size() {
    for (w, h, dpi) in [
        (1366, 728, 120),
        (1366, 700, 192),
        (800, 500, 96),
        (1920, 1040, 96),
        (3840, 2120, 144),
    ] {
        let work = RectI::new(0, 0, w, h);
        let g = layout(&query_view(40), work, dpi);
        let win = g.window();
        assert!(
            win.left >= work.left && win.top >= work.top,
            "{w}x{h}@{dpi}"
        );
        assert!(
            win.right <= work.right && win.bottom <= work.bottom,
            "{w}x{h}@{dpi}"
        );
        let glass = g.max_glass();
        assert!(
            win.left <= glass.left && win.top <= glass.top,
            "{w}x{h}@{dpi}"
        );
        assert!(
            win.right >= glass.right && win.bottom >= glass.bottom,
            "{w}x{h}@{dpi}"
        );
    }
}

#[test]
fn glass_height_follows_the_content_and_stops_at_the_maximum() {
    let mut last = 0;
    for apps in 0..40 {
        let h = layout(&query_view(apps), WORK, 96).glass().height();
        assert!(h >= last, "never shrinks while rows are added");
        assert!(h <= 600);
        last = h;
    }
    assert_eq!(last, 600);
}

#[test]
fn a_long_list_scrolls_by_whole_rows() {
    let v = query_view(40);
    let g = layout(&v, WORK, 96);
    // list area: 600 - 12 - 52 - 48 - 12 = 476: top hit 52, header 24, then 10 rows of 40 = 476.
    assert_eq!(g.rows_visible(), 11);
    let last = g.row_rect(10).unwrap();
    assert!(last.bottom <= g.footer_rect(FooterItem::Account).top);
    assert!(g.row_rect(11).is_none());

    let scrolled = layout(&View { first_row: 5, ..v }, WORK, 96);
    assert_eq!(scrolled.row_rect(4), None);
    let r5 = scrolled.row_rect(5).unwrap();
    assert_eq!(
        r5.top,
        scrolled.field().bottom,
        "no header inside a section"
    );
    assert_eq!(
        scrolled.glass().height(),
        g.glass().height(),
        "scrolling never changes the glass"
    );
    assert!(scrolled.rows_visible() >= 11);
}

#[test]
fn rows_never_overlap_or_leave_the_list_area() {
    for first in [0, 3, 12] {
        let g = layout(
            &View {
                first_row: first,
                ..query_view(40)
            },
            WORK,
            96,
        );
        let mut prev_bottom = g.field().bottom;
        for i in first..first + g.rows_visible() {
            let r = g.row_rect(i).unwrap();
            assert!(r.top >= prev_bottom);
            prev_bottom = r.bottom;
        }
        assert!(prev_bottom <= g.footer_rect(FooterItem::Account).top);
    }
}

#[test]
fn a_section_header_comes_with_the_first_row_of_its_section() {
    let rows = vec![
        row(Section::TopHit),
        row(Section::Apps),
        row(Section::Apps),
        row(Section::Settings),
        row(Section::Files),
    ];
    let g = layout(
        &View {
            query: "q".into(),
            rows,
            ..View::default()
        },
        WORK,
        96,
    );
    let sections: Vec<Section> = g.headers().iter().map(|(s, _)| *s).collect();
    assert_eq!(
        sections,
        [Section::Apps, Section::Settings, Section::Files],
        "no header for the top hit"
    );
    let (_, apps) = g.headers()[0];
    assert_eq!(apps.bottom, g.row_rect(1).unwrap().top);
    assert_eq!(apps.height(), 24);
    // Scrolled into the apps (a long list; 19 is clamped to the last full page): the Apps header is gone, the
    // Settings one stays.
    let mut rows = vec![row(Section::Apps); 20];
    rows.extend(vec![row(Section::Settings); 4]);
    let g = layout(
        &View {
            query: "q".into(),
            rows,
            first_row: 19,
            ..View::default()
        },
        WORK,
        96,
    );
    assert_eq!(g.headers().len(), 1);
    assert_eq!(g.headers()[0].0, Section::Settings);
}

#[test]
fn the_calculator_row_has_no_header_and_a_normal_height() {
    let rows = vec![row(Section::Calc), row(Section::Apps)];
    let g = layout(
        &View {
            query: "2+3".into(),
            rows,
            ..View::default()
        },
        WORK,
        96,
    );
    assert_eq!(g.row_rect(0).unwrap().height(), 40);
    assert_eq!(g.headers().len(), 1);
}
