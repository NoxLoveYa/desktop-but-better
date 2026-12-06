use super::*;

fn n(hwnd: isize, parent: isize, class: &str, pid: u32, visible: bool) -> Node {
    Node {
        hwnd,
        parent,
        class: class.into(),
        pid,
        visible,
    }
}

const EXPLORER: u32 = 100;
const APP: u32 = 200;

/// Windows 11 24H2: Progman holds DefView and a child WorkerW; a program renders into the WorkerW.
fn tree_24h2(with_app: bool) -> Vec<Node> {
    let mut v = vec![
        n(1, 0, "Progman", EXPLORER, true),
        n(2, 1, "SHELLDLL_DefView", EXPLORER, true),
        n(3, 2, "SysListView32", EXPLORER, false),
        n(4, 1, "WorkerW", EXPLORER, true),
        n(50, 0, "WorkerW", EXPLORER, false),
    ];
    if with_app {
        v.push(n(5, 4, "WPEDesktopDX11Window", APP, true));
    }
    v
}

/// Before 24H2: a top-level WorkerW with DefView (icons) and, behind it, the WorkerW programs render into.
fn tree_legacy(with_app: bool) -> Vec<Node> {
    let mut v = vec![
        n(1, 0, "Progman", EXPLORER, true),
        n(10, 0, "WorkerW", EXPLORER, true),
        n(11, 10, "SHELLDLL_DefView", EXPLORER, true),
        n(12, 0, "WorkerW", EXPLORER, true),
    ];
    if with_app {
        v.push(n(13, 12, "Chrome_RenderWidgetHostHWND", APP, true));
    }
    v
}

#[test]
fn the_24h2_layout_finds_the_child_worker_without_the_icons() {
    let l = detect(&tree_24h2(true), 1).unwrap();
    assert_eq!(
        (l.kind, l.window, l.progman),
        (LayerKind::WorkerChild, 4, 1)
    );
    assert!(l.app_rendered && !l.icons_excluded());
    // A child window cannot be a thumbnail source: Progman is.
    assert_eq!(l.candidates(), vec![1]);
}

#[test]
fn without_a_program_the_layer_is_not_app_rendered() {
    assert!(!detect(&tree_24h2(false), 1).unwrap().app_rendered);
    assert!(!detect(&tree_legacy(false), 1).unwrap().app_rendered);
}

#[test]
fn the_legacy_layout_skips_the_worker_with_the_icons_and_the_hidden_ones() {
    let l = detect(&tree_legacy(true), 1).unwrap();
    assert_eq!((l.kind, l.window), (LayerKind::WorkerTop, 12));
    assert!(l.app_rendered && l.icons_excluded());
    assert_eq!(l.candidates(), vec![12, 1]);
    // The icon worker is the only visible one: nothing to capture but Progman.
    let only_icons: Vec<Node> = tree_legacy(false)
        .into_iter()
        .filter(|n| n.hwnd != 12)
        .collect();
    let l = detect(&only_icons, 1).unwrap();
    assert_eq!((l.kind, l.window), (LayerKind::Progman, 1));
    assert!(!l.icons_excluded() && l.candidates() == vec![1]);
}

#[test]
fn a_hidden_or_missing_shell_gives_no_layer_or_progman() {
    assert!(detect(&[], 1).is_none());
    let l = detect(&[n(7, 0, "Progman", EXPLORER, true)], 0).unwrap();
    assert_eq!((l.kind, l.window), (LayerKind::Progman, 7));
    // A hidden child worker does not count.
    let mut t = tree_24h2(true);
    t[3].visible = false;
    assert_eq!(detect(&t, 1).unwrap().kind, LayerKind::Progman);
}

#[test]
fn a_window_of_the_shell_itself_does_not_make_the_layer_app_rendered() {
    let mut t = tree_24h2(false);
    t.push(n(6, 4, "SomeShellChild", EXPLORER, true));
    assert!(!detect(&t, 1).unwrap().app_rendered);
    // An invisible window of another process does not either.
    t.push(n(7, 4, "Hidden", APP, false));
    assert!(!detect(&t, 1).unwrap().app_rendered);
}

#[test]
fn placeholder_files_and_the_choice_of_the_layer() {
    assert!(is_placeholder_file(Path::new(
        r"C:\x\native-wallpaper\black.bmp"
    )));
    assert!(is_placeholder_file(Path::new("Blank.PNG")));
    assert!(
        !is_placeholder_file(Path::new("sunset.jpg"))
            && !is_placeholder_file(Path::new("TranscodedWallpaper"))
    );
    let plain = detect(&tree_24h2(false), 1).unwrap();
    let app = detect(&tree_24h2(true), 1).unwrap();
    assert!(!prefers_layer(&plain, Some(Path::new("sunset.jpg"))) && !prefers_layer(&plain, None));
    assert!(prefers_layer(&plain, Some(Path::new("black.bmp"))));
    assert!(prefers_layer(&app, Some(Path::new("sunset.jpg"))) && prefers_layer(&app, None));
}

#[test]
fn the_source_rect_is_the_crop_in_the_windows_own_coordinates() {
    // Two monitors side by side; the desktop window spans both from x = -1920.
    let desktop = Rect {
        left: -1920,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    let primary = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    let r = source_rect(desktop, primary, [480.0, 100.0, 1440.0, 180.0]);
    assert_eq!((r.left, r.top, r.right, r.bottom), (2400, 100, 3360, 180));
    // A child window that starts at the monitor: same origin as the monitor.
    let r = source_rect(primary, primary, [0.0, 0.0, 1920.0, 28.0]);
    assert_eq!((r.left, r.top, r.right, r.bottom), (0, 0, 1920, 28));
    // Never empty.
    let r = source_rect(primary, primary, [10.0, 10.0, 10.0, 10.0]);
    assert_eq!((r.right - r.left, r.bottom - r.top), (1, 1));
}

#[test]
fn a_window_that_misses_part_of_the_area_does_not_cover_it() {
    let monitor = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    let region = [480.0, 900.0, 1440.0, 1056.0];
    assert!(covers(monitor, monitor, region));
    assert!(covers(
        Rect {
            left: -1920,
            top: 0,
            right: 1920,
            bottom: 1080
        },
        monitor,
        region
    ));
    // A worker window that is only 1000 px tall, or that starts to the right of the area.
    assert!(!covers(
        Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1000
        },
        monitor,
        region
    ));
    assert!(!covers(
        Rect {
            left: 600,
            top: 0,
            right: 2520,
            bottom: 1080
        },
        monitor,
        region
    ));
}

#[test]
fn mean_luma_averages_the_pixels() {
    assert_eq!(mean_luma(&[]), 0.0);
    let px = [0, 0, 0, 255, 255, 255, 255, 255];
    assert!((mean_luma(&px) - 0.5).abs() < 1e-3);
}

#[test]
fn the_fallback_order_is_layer_then_file_then_sample() {
    let mut seen = Vec::new();
    let (v, s) = pick(
        || Ok(1),
        || -> Result<i32, String> { panic!("file must not run") },
        |s, e| seen.push((s, e.to_string())),
    );
    assert_eq!((v, s), (Some(1), Source::Layer));
    assert!(seen.is_empty());

    let (v, s) = pick(
        || Err("no layer".into()),
        || Ok(2),
        |s, e| seen.push((s, e.to_string())),
    );
    assert_eq!((v, s), (Some(2), Source::File));
    assert_eq!(seen, vec![(Source::Layer, "no layer".to_string())]);

    seen.clear();
    let (v, s) = pick(
        || Err::<i32, _>("a".into()),
        || Err("b".into()),
        |s, e| seen.push((s, e.to_string())),
    );
    assert_eq!((v, s), (None, Source::Sample));
    assert_eq!(
        seen,
        vec![
            (Source::Layer, "a".to_string()),
            (Source::File, "b".to_string())
        ]
    );
}
