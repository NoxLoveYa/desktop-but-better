//! What the desktop layer really shows: the wallpaper as it is on screen, also when a program draws it.
//!
//! `IDesktopWallpaper` names a picture file. A wallpaper program (Wallpaper Engine, Lively, Seelen UI, ...) keeps a
//! placeholder there (a black bitmap) and renders the real picture into a window of its own that sits in the
//! desktop layer, behind every window and behind the desktop icons. Decoding the file then shows nothing of it.
//!
//! This module captures that layer instead, with no screen capture of the monitor (other windows stay out):
//!
//! 1. The window tree of the shell ([`os::snapshot`], [`detect`]) says where the wallpaper is drawn. Windows 11 24H2
//!    and later: a `WorkerW` that is a *child* of `Progman`, a sibling below `SHELLDLL_DefView` (the icons).
//!    Before: a top-level `WorkerW` (made by the `0x052C` message to `Progman`) without `SHELLDLL_DefView`. Without
//!    either, `Progman` itself (icons included, nothing else to offer).
//! 2. A DWM thumbnail (`DwmRegisterThumbnail`) of that window, cropped to the wanted part of the monitor, is shown
//!    in a small hidden mirror window of ours ([`crate::backdrop::mirror_window`]), and one Windows.Graphics.Capture
//!    frame of the mirror is read back ([`crate::backdrop::capture`]). DWM composes the thumbnail from the window's
//!    own surface, so it works while other windows (the settings window included) cover the desktop and whatever the
//!    program renders with (a DirectX window of another process in the layer is composed like any other).
//!
//! A snapshot, not a stream: nothing runs between calls. [`watch`] gives the wake source for "the wallpaper changed".
//!
//! Pure parts (layout detection from a window tree, the source rectangle, the fallback rules) are tested here; the
//! capture is in [`os`] and has an ignored test that writes a PNG under `target/`.

pub mod os;
pub mod watch;

use std::path::Path;

use crate::backdrop::Rect;

/// One window of the desktop layer's tree. `snapshot` lists every top-level `Progman` and `WorkerW` and all their
/// descendants, depth first and top of the z-order first among siblings; top-level nodes have `parent == 0`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub hwnd: isize,
    pub parent: isize,
    pub class: String,
    pub pid: u32,
    pub visible: bool,
}

/// Where the wallpaper is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerKind {
    /// Windows 11 24H2 and later: a `WorkerW` child of `Progman`, below the icons. DWM cannot thumbnail a child
    /// window, so the capture takes `Progman` (icons included).
    WorkerChild,
    /// Before 24H2: a top-level `WorkerW` behind the one that holds the icons. Its thumbnail has no icons.
    WorkerTop,
    /// Neither exists: `Progman` itself, icons included.
    Progman,
}

/// The desktop layer found by [`detect`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer {
    pub kind: LayerKind,
    /// The window the wallpaper is drawn in (`Progman` for [`LayerKind::Progman`]).
    pub window: isize,
    pub progman: isize,
    /// A visible window of another process than the shell sits in the layer: a wallpaper program renders it, so the
    /// file `IDesktopWallpaper` names is not what is on screen.
    pub app_rendered: bool,
}

impl Layer {
    /// The windows to try as thumbnail source, best first. DWM takes top-level windows only (`DwmRegisterThumbnail`
    /// on the child `WorkerW` of 24H2 fails with E_INVALIDARG, measured), so a child worker is not tried and the
    /// source is `Progman`, whose thumbnail holds its children: the program's window and the icons too. A top-level
    /// worker (before 24H2) is tried first, with `Progman` behind it for a worker that does not cover the area.
    pub fn candidates(&self) -> Vec<isize> {
        match self.kind {
            LayerKind::WorkerTop => vec![self.window, self.progman],
            LayerKind::WorkerChild | LayerKind::Progman => vec![self.progman],
        }
    }

    /// The icons are not in a capture of this layer (see [`Layer::candidates`]: only a top-level worker can be the
    /// source on its own).
    pub fn icons_excluded(&self) -> bool {
        self.kind == LayerKind::WorkerTop
    }
}

fn is_ancestor(nodes: &[Node], ancestor: isize, mut hwnd: isize) -> bool {
    // The tree is a few levels deep; the bound keeps a cycle in a bad snapshot from looping.
    for _ in 0..16 {
        let Some(n) = nodes.iter().find(|n| n.hwnd == hwnd) else {
            return false;
        };
        if n.parent == ancestor {
            return true;
        }
        if n.parent == 0 {
            return false;
        }
        hwnd = n.parent;
    }
    false
}

/// Finds the desktop layer in a window tree. `shell` is `GetShellWindow()` (`Progman`). `None` without a `Progman`.
pub fn detect(nodes: &[Node], shell: isize) -> Option<Layer> {
    let progman = nodes
        .iter()
        .find(|n| n.hwnd == shell)
        .or_else(|| nodes.iter().find(|n| n.parent == 0 && n.class == "Progman"))?;
    let has_icons = |w: &Node| {
        nodes
            .iter()
            .any(|n| n.class == "SHELLDLL_DefView" && is_ancestor(nodes, w.hwnd, n.hwnd))
    };
    let worker = nodes
        .iter()
        .find(|n| n.class == "WorkerW" && n.visible && n.parent == progman.hwnd)
        .map(|w| (LayerKind::WorkerChild, w))
        .or_else(|| {
            nodes
                .iter()
                .find(|n| n.class == "WorkerW" && n.visible && n.parent == 0 && !has_icons(n))
                .map(|w| (LayerKind::WorkerTop, w))
        });
    let (kind, window) = match worker {
        Some((kind, w)) => (kind, w),
        None => (LayerKind::Progman, progman),
    };
    let app_rendered = kind != LayerKind::Progman
        && nodes.iter().any(|n| {
            n.visible
                && n.pid != progman.pid
                && n.pid != 0
                && n.hwnd != window.hwnd
                && is_ancestor(nodes, window.hwnd, n.hwnd)
        });
    Some(Layer {
        kind,
        window: window.hwnd,
        progman: progman.hwnd,
        app_rendered,
    })
}

/// A file name that stands for "no picture": what a wallpaper program (or Windows) leaves where the picture is drawn
/// by something else.
pub fn is_placeholder_file(path: &Path) -> bool {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        stem.as_str(),
        "black" | "blank" | "empty" | "transparent" | "placeholder"
    )
}

/// Whether the captured layer, not the decoded file, tells what the wallpaper looks like: a program renders the
/// layer, or the reported file is a placeholder.
pub fn prefers_layer(layer: &Layer, file: Option<&Path>) -> bool {
    layer.app_rendered || file.is_some_and(is_placeholder_file)
}

/// `region` (monitor pixels, `[x0, y0, x1, y1]`) of `monitor` as a rectangle in the coordinates of `window`'s own
/// surface (the thumbnail's source rectangle), at least one pixel each way.
pub fn source_rect(window: Rect, monitor: Rect, region: [f32; 4]) -> Rect {
    let to_x = |v: f32| (monitor.left as f32 + v - window.left as f32).round() as i32;
    let to_y = |v: f32| (monitor.top as f32 + v - window.top as f32).round() as i32;
    let (left, top) = (to_x(region[0]), to_y(region[1]));
    Rect {
        left,
        top,
        right: to_x(region[2]).max(left + 1),
        bottom: to_y(region[3]).max(top + 1),
    }
}

/// The window's rectangle holds the whole wanted area (a source that does not is not a full picture of it).
pub fn covers(window: Rect, monitor: Rect, region: [f32; 4]) -> bool {
    let r = source_rect(window, monitor, region);
    r.left >= 0
        && r.top >= 0
        && r.right <= window.right - window.left
        && r.bottom <= window.bottom - window.top
}

/// Mean luma (0 to 1) of straight RGBA8 pixels.
pub fn mean_luma(rgba: &[u8]) -> f32 {
    let n = rgba.len() / 4;
    if n == 0 {
        return 0.0;
    }
    let sum: f64 = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| f64::from(crate::wallpaper::luma([p[0], p[1], p[2]])))
        .sum();
    (sum / n as f64) as f32
}

/// What a capture of the layer returned.
#[derive(Clone, Debug)]
pub struct Captured {
    /// Straight RGBA8, rows from the top, `size[0] * size[1] * 4` bytes, opaque.
    pub rgba: Vec<u8>,
    pub size: [u32; 2],
    pub layer: Layer,
    /// The window whose thumbnail it is (the layer's, or `Progman` after a fall-through).
    pub source: isize,
    /// Why the windows tried before `source` were not used (empty when the first one worked).
    pub tried: Vec<String>,
}

/// The preview crop of the settings window: the middle of `monitor` ([`crate::wallpaper::crop_area`] with `out`'s
/// aspect), captured from the desktop layer and scaled to `out` px. `Err` when there is no layer or no capture.
/// Blocks; call it from a worker thread.
pub fn capture_crop(monitor: Rect, out: [u32; 2], width_frac: f32) -> Result<Captured, String> {
    let layer = os::detect_now().ok_or("no desktop window (Progman)")?;
    let mon = [
        monitor.width().max(1) as u32,
        monitor.height().max(1) as u32,
    ];
    let region =
        crate::wallpaper::crop_area(mon, out[0].max(1) as f32 / out[1].max(1) as f32, width_frac);
    os::capture_region(layer, monitor, region, out)
}

/// The top-bar text colour follow-up (to wire in `dbb-shell`, `top_bar` wallpaper worker, before the
/// `wallpaper::sample` file path): the mean luma of the layer under the top `strip_h` px of `monitor`, when the layer
/// is app-rendered or `file` (what `IDesktopWallpaper` reports) is a placeholder; `None` otherwise or when the capture
/// fails, and the caller keeps its file-based sample. Blocks about 100 ms: call it from a worker thread.
pub fn layer_luma(monitor: Rect, strip_h: i32, file: Option<&Path>) -> Option<f32> {
    let layer = os::detect_now()?;
    if !prefers_layer(&layer, file) {
        return None;
    }
    let region = [
        0.0,
        0.0,
        monitor.width().max(1) as f32,
        strip_h.max(1) as f32,
    ];
    // The strip's average needs no more than a few samples per axis; DWM scales the thumbnail down for us.
    match os::capture_region(layer, monitor, region, [160, 4]) {
        Ok(c) => Some(mean_luma(&c.rgba)),
        Err(e) => {
            log::info!("desktop layer luma: {e}");
            None
        }
    }
}

/// Where a preview picture came from, best first ([`pick`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The captured desktop layer.
    Layer,
    /// The decoded wallpaper file.
    File,
    /// Neither: the caller shows its sample backdrop.
    Sample,
}

/// The fallback order of the preview: the captured layer, then the decoded file, then nothing (the sample backdrop).
/// Each step runs only when the one before failed; the reasons go to `why`.
pub fn pick<T>(
    layer: impl FnOnce() -> Result<T, String>,
    file: impl FnOnce() -> Result<T, String>,
    mut why: impl FnMut(Source, &str),
) -> (Option<T>, Source) {
    match layer() {
        Ok(v) => return (Some(v), Source::Layer),
        Err(e) => why(Source::Layer, &e),
    }
    match file() {
        Ok(v) => (Some(v), Source::File),
        Err(e) => {
            why(Source::File, &e);
            (None, Source::Sample)
        }
    }
}

#[cfg(test)]
mod tests {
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
        assert!(
            !prefers_layer(&plain, Some(Path::new("sunset.jpg"))) && !prefers_layer(&plain, None)
        );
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
}
