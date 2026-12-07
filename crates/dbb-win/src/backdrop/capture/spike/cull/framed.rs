//! Measurement (ignored test): whether the union cull changes a pixel of the mirror for real `WS_OVERLAPPEDWINDOW` windows
//! (rounded corners, an invisible resize border, a translucent border ring, a shadow).
//!
//! `B` and `C` are framed windows, `C` over `B`, with their visible frames touching or overlapping; `A` is a still frameless
//! window under both. For each case a region of one mirror is shown with and without the cull and the bytes of the region
//! are compared. A control drops `A` by hand to show the case could have differed.
//!
//! `cargo test -p dbb-win --lib capture::spike::cull::framed -- --ignored --nocapture --test-threads 1`

use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{
        DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW,
        DWMWA_SYSTEMBACKDROP_TYPE,
    },
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::DestroyWindow},
};

use super::{differing, differing_pixels, move_to, per_monitor_aware, pump, window, Mirror, Spec};
use crate::{
    backdrop::{
        geometry::{Rect, Region},
        windows_set::{frame_bounds, Behind, WinEntry},
    },
    monitor::{secondary_monitor, MonitorInfo},
};

/// `B` and `C`: `WS_OVERLAPPEDWINDOW` windows, `C` over `B`; `A` is a still frameless window under both. Returns the
/// windows and the visible frame of `B` (`C` has the same top and height). `C` is where [`overlap`] puts it.
fn framed_scene(mon: &MonitorInfo) -> ([HWND; 3], Rect) {
    let spec = |x, colour, framed| Spec {
        x: mon.x + x,
        y: mon.y + if framed { 250 } else { 100 },
        w: if framed { 360 } else { 1000 },
        h: if framed { 420 } else { 700 },
        colour,
        animated: false,
        framed,
    };
    let a = window(spec(50, 0x30_8040, false));
    let b = window(spec(200, 0x20_20C0, true));
    let c = window(spec(700, 0xC0_4020, true));
    set_backdrop(b);
    pump(300);
    let fb = frame_bounds(b.0 as isize).expect("frame of B");
    ([a, b, c], fb)
}

/// Sets the system backdrop type of `B` from `DBB_CULL_BACKDROP` (`main`, `tabbed` or `transient`: Mica, Mica Alt,
/// acrylic): what the cull must not take for opaque shows in the case "inside its title bar". Unset: none.
fn set_backdrop(b: HWND) {
    let Ok(kind) = std::env::var("DBB_CULL_BACKDROP") else {
        return;
    };
    let value = match kind.as_str() {
        "main" => DWMSBT_MAINWINDOW,
        "tabbed" => DWMSBT_TABBEDWINDOW,
        _ => DWMSBT_TRANSIENTWINDOW,
    };
    // SAFETY: our own window and a live local of the size the attribute takes.
    unsafe {
        DwmSetWindowAttribute(
            b,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &value.0 as *const i32 as *const std::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        )
    }
    .expect("backdrop type");
    println!("[cull] B has the system backdrop type {kind}");
}

/// Moves `C` so that its visible frame overlaps the visible frame `fb` of `B` by `overlap` pixels (0: they touch).
fn overlap(c: HWND, fb: Rect, overlap: i32) {
    let fc = frame_bounds(c.0 as isize).expect("frame of C");
    let crect = crate::backdrop::windows_set::window_rect(c.0 as isize).expect("rect of C");
    // C's window rectangle starts `inset` before its visible frame.
    move_to(c, fb.right - overlap - (fc.left - crect.left), crect.top);
    pump(300);
    let fc = frame_bounds(c.0 as isize).expect("frame of C");
    assert_eq!(
        (fc.left, fc.top, fc.bottom),
        (fb.right - overlap, fb.top, fb.bottom),
        "the frames are where they should be"
    );
}

/// The bytes of `part` out of the BGRA frame `pixels` of the mirror over `whole`.
fn crop(pixels: &[u8], whole: Region, part: Region) -> Vec<u8> {
    let stride = whole.w as usize * 4;
    let (dx, dy) = ((part.x - whole.x) as usize, (part.y - whole.y) as usize);
    (dy..dy + part.h as usize)
        .flat_map(|row| {
            let start = row * stride + dx * 4;
            pixels[start..start + part.w as usize * 4].iter().copied()
        })
        .collect()
}

/// One case of the framed scene.
struct Case {
    /// How far `C`'s frame overlaps `B`'s.
    overlap: i32,
    name: &'static str,
    /// The part of the mirror the cull is judged on.
    region: Region,
    /// Whether `A` must be culled there.
    a_is_culled: bool,
}

/// One case: with and without the cull, `A` must be culled or kept as `a_is_culled` says, and the mirror (the part of it
/// over `case.region`) must show the same pixels either way. The mirror covers `whole`, which holds every case.
fn framed_case(mirror: &Mirror, whole: Region, scene: &[HWND; 3], case: &Case) {
    let (name, region) = (case.name, case.region);
    let ours = scene.map(|h| h.0 as isize);
    let accept = move |h: isize| ours.contains(&h);
    let (with, without) = (
        mirror.list(region, true, &accept),
        mirror.list(region, false, &accept),
    );
    let has_a = |b: &Behind| b.entries.iter().any(|e| e.hwnd == ours[0] && !e.culled);
    assert!(has_a(&without), "{name}: A is behind the region");
    assert_eq!(has_a(&with), !case.a_is_culled, "{name}: A culled or kept");
    let seen = |entries: &[WinEntry]| crop(&mirror.show(entries, whole, 1).pixels, whole, region);
    let (all, culled) = (seen(&without.entries), seen(&with.entries));
    let bytes = differing(&all, &culled);
    // Control: drop A by hand, whatever the geometry says.
    let forced: Vec<WinEntry> = without
        .entries
        .iter()
        .filter(|e| e.hwnd != ours[0])
        .cloned()
        .collect();
    let control = differing(&all, &seen(&forced));
    let shown = |b: &Behind| b.entries.iter().filter(|e| !e.culled).count();
    println!(
        "[cull] {name:<36}: thumbnails shown {} -> {}, {bytes} of {} region bytes differ; dropping A by hand would change {control}",
        shown(&without),
        shown(&with),
        all.len()
    );
    if bytes != 0 {
        let at = differing_pixels(&all, &culled, region.w);
        println!("[cull] differing columns (x, first y): {at:?}");
    }
    assert_eq!(bytes, 0, "{name}: the cull changed the mirror");
}

/// The cases: regions across the seam of two touching frames (the translucent border of each shows `A`), across two
/// overlapping frames (the inside of one covers the border and the corner of the other), and on and beside the frame edge
/// of one window.
fn framed_cases(f: Rect, dpi: i32) -> Vec<Case> {
    let at = |x, y, w, h| Region { x, y, w, h };
    let case = |overlap, name, region, a_is_culled| Case {
        overlap,
        name,
        region,
        a_is_culled,
    };
    let (touch, over) = (f.right, f.right - 12);
    let (corner, c_left) = (16 * dpi / 96, f.right - 24);
    vec![
        case(
            0,
            "touching, seam below the corners",
            at(touch - 100, f.top + 100, 200, 60),
            false,
        ),
        case(
            0,
            "touching, seam at the corners",
            at(touch - 10, f.top, 20, 6),
            false,
        ),
        case(
            24,
            "overlapping, below the corners",
            at(over - 100, f.top + 100, 200, 60),
            true,
        ),
        case(
            24,
            "overlapping, just under the corners",
            at(over - 10, f.top + corner, 20, 20),
            true,
        ),
        case(
            24,
            "overlapping, C's corner over B",
            at(c_left + 2, f.top + 2, 4, 4),
            true,
        ),
        case(
            24,
            "one window, region on its frame edge",
            at(f.left, f.top + 100, 20, 60),
            false,
        ),
        case(
            24,
            "one window, a pixel inside its edge",
            at(f.left + 1, f.top + 100, 20, 60),
            true,
        ),
        case(
            24,
            "one window, inside its title bar",
            at(f.left + 60, f.top + 8, 100, 16),
            true,
        ),
    ]
}

#[test]
#[ignore = "opens windows on the secondary monitor and captures a mirror; run by hand"]
fn framed_covers_hide_exactly_what_they_hide() {
    per_monitor_aware();
    let Some(mon) = secondary_monitor() else {
        println!("[cull] no secondary monitor: nothing measured");
        return;
    };
    let (windows, f) = framed_scene(&mon);
    // SAFETY: a plain call with our own window.
    let dpi = unsafe { GetDpiForWindow(windows[1]) } as i32;
    println!(
        "[cull] framed windows at {dpi} DPI ({} %), B's frame {f:?}",
        dpi * 100 / 96
    );
    let cases = framed_cases(f, dpi);
    let bounds = cases
        .iter()
        .map(|c| c.region.rect())
        .reduce(|a, b| a.union(&b));
    let bounds = bounds.expect("cases");
    let whole = Region {
        x: bounds.left,
        y: bounds.top,
        w: bounds.width() as u32,
        h: bounds.height() as u32,
    };
    // One mirror for every case: a capture session per case would be a lot of them.
    let mirror = Mirror::start(whole);
    let mut placed = -1;
    for case in &cases {
        if case.overlap != placed {
            overlap(windows[2], f, case.overlap);
            placed = case.overlap;
        }
        framed_case(&mirror, whole, &windows, case);
    }
    drop(mirror);
    // SAFETY: our own windows, destroyed on the thread that made them.
    unsafe {
        for h in windows {
            let _ = DestroyWindow(h);
        }
    }
}
