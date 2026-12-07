//! Measurement (ignored test): whether a window that repaints keeps the mirror busy when its thumbnail is registered but
//! not visible (`DWM_THUMBNAIL_PROPERTIES::fVisible = false`), as against not registered at all.
//!
//! The scene is the first test's: `A` repaints every 16 ms under the opaque `B` and `C` that cover the region together. The
//! mirror frames a second are counted with `A` registered and visible (no cull), not registered, registered hidden and
//! registered with no property set. A hidden thumbnail that costs no frames lets the tracker keep every culled window
//! registered and uncover one by setting `fVisible`, not by registering it again (what `ThumbSet` does with
//! `WinEntry::culled`).
//!
//! `cargo test -p dbb-win --lib capture::spike::cull::hidden -- --ignored --nocapture`

use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{
        DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
        DWM_THUMBNAIL_PROPERTIES,
    },
    UI::WindowsAndMessaging::DestroyWindow,
};

use super::{per_monitor_aware, pump, window, Mirror, Spec};
use crate::{
    backdrop::{
        geometry::Region,
        thumbs::{Posing, ThumbSet},
        windows_set::{window_rect, WinEntry},
    },
    monitor::secondary_monitor,
};

/// How `A` is registered.
#[derive(Clone, Copy, Debug)]
enum Registered {
    /// Not at all.
    No,
    /// Registered and shown over the whole region (no cull).
    Visible,
    /// Registered with `fVisible = false`.
    Hidden,
    /// Registered and left as DWM makes it, no property set.
    Untouched,
}

fn entry(h: HWND) -> WinEntry {
    WinEntry {
        hwnd: h.0 as isize,
        rect: window_rect(h.0 as isize).expect("rect"),
        culled: false,
    }
}

/// Registers `a` on `dest` by hand, hidden when `hide`.
fn register_by_hand(dest: HWND, a: HWND, hide: bool) -> isize {
    // SAFETY: two live windows of ours; the caller unregisters the handle.
    let handle = unsafe { DwmRegisterThumbnail(dest, a) }.expect("register A");
    if hide {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: 0x8,
            fVisible: false.into(),
            ..Default::default()
        };
        // SAFETY: a live thumbnail of ours and a valid description.
        unsafe { DwmUpdateThumbnailProperties(handle, &props) }.expect("hide A");
    }
    handle
}

/// The mirror frames a second over 4 s with `A` registered as `how`, `B` and `C` always shown.
fn frames_per_s(mirror: &Mirror, region: Region, [a, b, c]: [HWND; 3], how: Registered) -> f64 {
    let dest = mirror.dest;
    let mut set = ThumbSet::new(dest.0 as isize, region, true);
    let raw = match how {
        Registered::No | Registered::Visible => None,
        Registered::Hidden | Registered::Untouched => {
            Some(register_by_hand(dest, a, matches!(how, Registered::Hidden)))
        }
    };
    let mut shown = vec![entry(b), entry(c)];
    if matches!(how, Registered::Visible) {
        shown.insert(0, entry(a));
    }
    set.apply(&shown, &Posing::none());
    pump(500);
    *mirror.frames.lock().unwrap() = 0;
    pump(4000);
    let frames = *mirror.frames.lock().unwrap();
    drop(set);
    if let Some(handle) = raw {
        // SAFETY: registered above, unregistered once.
        let _ = unsafe { DwmUnregisterThumbnail(handle) };
    }
    pump(200);
    frames as f64 / 4.0
}

#[test]
#[ignore = "opens windows on the secondary monitor and captures a mirror; run by hand"]
fn a_hidden_thumbnail_of_a_repainting_window() {
    per_monitor_aware();
    let Some(mon) = secondary_monitor() else {
        println!("[cull] no secondary monitor: nothing measured");
        return;
    };
    let popup = |x, y, w, h, colour, animated| {
        window(Spec {
            x: mon.x + x,
            y: mon.y + y,
            w,
            h,
            colour,
            animated,
            framed: false,
        })
    };
    let a = popup(50, 150, 700, 400, 0x30_8040, true);
    let b = popup(100, 200, 300, 300, 0x20_20C0, false);
    let c = popup(380, 200, 300, 300, 0xC0_4020, false);
    let region = Region {
        x: mon.x + 300,
        y: mon.y + 300,
        w: 200,
        h: 100,
    };
    let mirror = Mirror::start(region);
    for how in [
        Registered::Visible,
        Registered::No,
        Registered::Hidden,
        Registered::Untouched,
        Registered::No,
        Registered::Hidden,
    ] {
        let rate = frames_per_s(&mirror, region, [a, b, c], how);
        println!("[cull] A {how:<10?}: {rate:.1} mirror frames/s while A repaints under B and C");
    }
    drop(mirror);
    // SAFETY: our own windows, destroyed on the thread that made them.
    unsafe {
        for h in [a, b, c] {
            let _ = DestroyWindow(h);
        }
    }
}
