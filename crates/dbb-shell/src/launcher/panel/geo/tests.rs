use dbb_launcher::layout::{layout, RectI};
use dbb_launcher::view::View;

use super::*;

fn geo(work: RectI, dpi: u32) -> Geometry {
    layout(&View::default(), work, dpi)
}

#[test]
fn the_plan_is_the_maximum_glass_and_a_film_around_it() {
    let g = geo(RectI::new(0, 0, 1920, 1080), 96);
    let plan = plan_of(&g, 96);
    assert_eq!(plan.glass, rect_of(g.max_glass()));
    assert_eq!(plan.radius, 22);
    assert_eq!(plan.margin, 44, "the film has room on every side here");
    // The host makes the window the glass grown by the margin: it is the layout's window.
    assert_eq!(plan.outer(), rect_of(g.window()));
}

#[test]
fn the_window_never_goes_past_the_work_area() {
    // A narrow, short work area: the film is cut on some sides.
    let work = RectI::new(100, 50, 600, 450);
    let g = geo(work, 96);
    let plan = plan_of(&g, 96);
    let outer = plan.outer();
    assert!(outer.left >= work.left && outer.right <= work.right);
    assert!(
        outer.top >= work.top && outer.bottom <= work.bottom,
        "{outer:?}"
    );
    // The glass did not move for it.
    assert_eq!(plan.glass, rect_of(g.max_glass()));
}

#[test]
fn the_plan_scales_with_the_dpi() {
    let g = geo(RectI::new(0, 0, 3840, 2160), 192);
    let plan = plan_of(&g, 192);
    assert_eq!(plan.radius, 44);
    assert_eq!(plan.margin, 88);
    assert_eq!(plan.glass.right - plan.glass.left, 1360);
}

#[test]
fn every_view_of_one_open_gives_the_same_plan() {
    use dbb_launcher::catalog::Tile;
    use dbb_launcher::intent::Target;
    use dbb_launcher::view::{Row, Section};
    let work = RectI::new(0, 0, 1920, 1080);
    let empty = plan_of(&layout(&View::default(), work, 96), 96);
    let tile = |n: usize| Tile {
        key: format!("app:{n}"),
        name: n.to_string(),
        launch: Target::AppsFolder(n.to_string()),
        admin_path: None,
    };
    let row = |n: usize| Row {
        section: Section::Apps,
        key: format!("app:{n}"),
        kind: dbb_launcher::catalog::Kind::App,
        title: n.to_string(),
        detail: String::new(),
        icon: None,
        armed: false,
    };
    let views = [
        View {
            tiles: (0..18).map(tile).collect(),
            ..View::default()
        },
        View {
            query: "a".into(),
            rows: (0..40).map(row).collect(),
            ..View::default()
        },
        View {
            query: "a".into(),
            rows: vec![row(1)],
            first_row: 0,
            ..View::default()
        },
    ];
    for v in &views {
        assert_eq!(plan_of(&layout(v, work, 96), 96), empty);
    }
}
