//! M2, the thumbnail mirror: the mirror window holds one DWM thumbnail
//! (`DwmRegisterThumbnail`) per window behind the region, in z-order.
//!
//! [`ThumbSet`] is the thumbnails of one mirror window: it diffs a window list (`windows_set::
//! behind`, bottom to top) against what is registered, registers the thumbnails of the
//! windows that changed (DWM draws them in registration order: the first one registered is the
//! bottom one, see the README) and sets `rcSource` / `rcDestination` so each window lands at
//! its screen position minus the region origin, clipped to the region. A window that is being
//! animated (LB2b-3, `anim.rs`) is laid out scaled and faded by its [`Pose`].
//!
//! [`crate::thumb_tracker::ThumbTracker`] runs it on the WinEvent thread: every structural event
//! rebuilds the list, a location change of a window already in the set only updates its two
//! rectangles, an animation tick only updates the poses. Nothing runs between events.

use std::{collections::HashSet, ffi::c_void};

use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Dwm::{
        DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
        DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES,
    },
};

use crate::{
    anim::{Animator, Pose},
    layout::Region,
    shadow_margin::{shadow_margin, window_dpi, window_margin, Margin},
    window_detail::{animates, layered_opacity},
    windows_set::{self, hwnd, Rect, WinEntry},
};

const DWM_TNP_RECTDESTINATION: u32 = 0x1;
const DWM_TNP_RECTSOURCE: u32 = 0x2;
const DWM_TNP_OPACITY: u32 = 0x4;
const DWM_TNP_VISIBLE: u32 = 0x8;

/// What DWM was last told about a thumbnail (an unchanged update would still make DWM produce a
/// mirror frame, so nothing is sent when it would say the same).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Applied {
    Never,
    Hidden,
    Shown { source: Rect, dest: Rect, opacity: u8 },
}

struct Thumb {
    src: isize,
    handle: isize,
    /// The window rectangle the thumbnail was last laid out for.
    rect: Rect,
    /// DWM showed its no-preview placeholder for this window: the thumbnail is hidden.
    placeholder: bool,
    /// The layered opacity the thumbnail was last laid out with.
    opacity: u8,
    /// The shadow margin of the window's DPI, and `dpi / 96`: read while the window is alive, kept for
    /// a window that is leaving (a destroyed window has no DPI).
    margin: Margin,
    dpi_scale: f32,
    /// DWM animates this window (`window_detail::animates`), read while the window is alive.
    animated: bool,
    /// The pose of the running animation, `None` for a window at rest.
    pose: Option<Pose>,
    applied: Applied,
}

/// The poses to lay the thumbnails out with: the animator asked at one time (the time of the frame the
/// update shows in), or none.
pub struct Posing<'a> {
    animator: Option<&'a Animator>,
    at: i64,
}

impl<'a> Posing<'a> {
    pub fn none() -> Self {
        Self { animator: None, at: 0 }
    }

    pub fn at(animator: &'a Animator, at: i64) -> Self {
        Self { animator: Some(animator), at }
    }

    fn pose(&self, h: isize) -> Option<Pose> {
        self.animator.and_then(|a| a.pose_of(h, self.at))
    }

    /// The window is leaving (hidden or destroyed): its styles, DPI and layered attributes cannot be
    /// read from it any more.
    fn leaving(&self, h: isize) -> bool {
        self.animator.is_some_and(|a| a.is_exiting(h))
    }
}

/// What the tracker needs to know about one registered thumbnail.
#[derive(Clone, Copy, Debug)]
pub struct ThumbInfo {
    pub rect: Rect,
    pub dpi_scale: f32,
    pub animated: bool,
}

/// The thumbnails of one mirror window, bottom to top.
pub struct ThumbSet {
    dest: isize,
    region: Region,
    thumbs: Vec<Thumb>,
    /// Windows in the list whose thumbnail is DWM's no-preview placeholder (hidden).
    placeholders: HashSet<isize>,
    /// Registrations DWM refused (the window cannot be thumbnailed).
    pub refused: u64,
}

fn rect_of(r: Rect) -> RECT {
    RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// `(rcSource, rcDestination)` of the thumbnail of a window at `window` for a mirror that
/// covers `region`. The source is the window rectangle grown by `margin` (window coordinates,
/// negative on the left and top: DWM draws the window's own shadow in the part past the
/// window), the destination is the same rectangle in mirror coordinates, 1:1. No hand
/// clipping: DWM clips the destination to the mirror, the part of the destination that is
/// outside it (negative or past the mirror's size) is not drawn. `None` when the grown
/// rectangle does not touch the region.
#[cfg(test)]
pub fn layout_thumbnail(window: Rect, margin: Margin, region: Region) -> Option<(Rect, Rect)> {
    layout_posed(window, margin, region, None)
}

/// [`layout_thumbnail`] for a window that is being animated: the grown rectangle scaled by the pose
/// about its anchor (the window and its shadow scale together) is the destination, and the source is
/// the grown window with each end moved by a few pixels (`Pose::fit`), so DWM scales the thumbnail and
/// the window's edges land to a fraction of a pixel. `None` when the scaled rectangle does not touch
/// the region.
pub fn layout_posed(
    window: Rect,
    margin: Margin,
    region: Region,
    pose: Option<&Pose>,
) -> Option<(Rect, Rect)> {
    let grown = margin.grow(window);
    let (source, shown) = match pose {
        None => (
            Rect {
                left: -margin.left,
                top: -margin.top,
                right: window.width() + margin.right,
                bottom: window.height() + margin.bottom,
            },
            grown,
        ),
        // The source moves by a pixel or two too, so the window's edges land to a fraction of a pixel.
        Some(p) => p.fit(window, margin),
    };
    shown.intersect(&Rect::of_region(region))?;
    let dest = Rect {
        left: shown.left - region.x,
        top: shown.top - region.y,
        right: shown.right - region.x,
        bottom: shown.bottom - region.y,
    };
    Some((source, dest))
}

/// The source size DWM reports for a thumbnail whose window has no surface of its own (a
/// layered window nobody ever painted: the 16×16 message windows of Tao, winit and the like):
/// the generic "no preview" picture, a white gradient with a window icon, 200×109 on build
/// 26300, whatever the window's size. Drawn into the mirror it is a visible error.
const PLACEHOLDER_SIZE: (i32, i32) = (200, 109);

/// True when `source` (what `DwmQueryThumbnailSourceSize` says) is the placeholder and the
/// window is not itself about that size (a real 200×109 window reports its own size; a window
/// reports at most its frame less the invisible resize border, 16 px).
pub fn is_placeholder(source: (i32, i32), window: Rect) -> bool {
    source == PLACEHOLDER_SIZE
        && ((window.width() - PLACEHOLDER_SIZE.0).abs() > 16
            || (window.height() - PLACEHOLDER_SIZE.1).abs() > 16)
}

/// How many thumbnails at the bottom of `current` (windows, bottom to top) `wanted` keeps: the longest
/// common prefix.
fn common_bottom(current: &[isize], wanted: &[isize]) -> usize {
    current.iter().zip(wanted).take_while(|(a, b)| a == b).count()
}

/// True when making `current` into `wanted` unregisters the thumbnail of a window `leaving` says
/// is leaving (its exit animation runs): `apply` registers every thumbnail above the common bottom
/// again, and the window of a close may be destroyed by then, so DWM refuses it and the fade is lost.
pub fn drops_leaving(current: &[isize], wanted: &[isize], leaving: impl Fn(isize) -> bool) -> bool {
    current[common_bottom(current, wanted)..].iter().any(|&h| leaving(h))
}

/// `dpi / 96` of a window (a DPI of 0, a window that is gone, counts as 96).
fn dpi_scale(src: isize) -> f32 {
    match window_dpi(src) {
        0 => 1.0,
        dpi => dpi as f32 / 96.0,
    }
}

impl ThumbSet {
    pub fn new(dest: isize, region: Region) -> Self {
        Self {
            dest,
            region,
            thumbs: Vec::new(),
            placeholders: HashSet::new(),
            refused: 0,
        }
    }

    pub fn region(&self) -> Region {
        self.region
    }

    pub fn set_region(&mut self, region: Region) {
        self.region = region;
    }

    pub fn contains(&self, src: isize) -> bool {
        self.thumbs.iter().any(|t| t.src == src)
    }

    /// The windows whose thumbnails are registered, bottom to top.
    pub fn windows(&self) -> impl Iterator<Item = isize> + '_ {
        self.thumbs.iter().map(|t| t.src)
    }

    /// How many thumbnails are registered.
    pub fn len(&self) -> usize {
        self.thumbs.len()
    }

    /// Whether `apply(entries, ..)` would unregister the thumbnail of a window `leaving` says is
    /// leaving ([`drops_leaving`]).
    pub fn would_drop_leaving(&self, entries: &[WinEntry], leaving: impl Fn(isize) -> bool) -> bool {
        let current: Vec<isize> = self.thumbs.iter().map(|t| t.src).collect();
        let wanted: Vec<isize> = entries.iter().map(|e| e.hwnd).collect();
        drops_leaving(&current, &wanted, leaving)
    }

    pub fn info(&self, src: isize) -> Option<ThumbInfo> {
        self.thumbs.iter().find(|t| t.src == src).map(|t| ThumbInfo {
            rect: t.rect,
            dpi_scale: t.dpi_scale,
            animated: t.animated,
        })
    }

    /// Tells DWM how thumbnail `i` looks now, unless it was told the same already. Hidden when the
    /// grown, posed window misses the region or the window has no content of its own (`placeholder`);
    /// the thumbnail's opacity is the window's layered opacity times the pose's.
    fn lay_out(&mut self, i: usize) {
        let region = self.region;
        let t = &mut self.thumbs[i];
        let want = match layout_posed(t.rect, t.margin, region, t.pose.as_ref()) {
            Some((source, dest)) if !t.placeholder => {
                let fade = t.pose.map_or(1.0, |p| p.opacity.clamp(0.0, 1.0));
                Applied::Shown {
                    source,
                    dest,
                    // A layered window with LWA_ALPHA is composed at that opacity on the monitor;
                    // its thumbnail would be drawn at full opacity.
                    opacity: (f32::from(t.opacity) * fade).round() as u8,
                }
            }
            _ => Applied::Hidden,
        };
        if want == t.applied {
            return;
        }
        let props = match want {
            Applied::Shown { source, dest, opacity } => DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_OPACITY | DWM_TNP_VISIBLE,
                rcDestination: rect_of(dest),
                rcSource: rect_of(source),
                opacity,
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
            },
            Applied::Hidden | Applied::Never => DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_VISIBLE,
                fVisible: false.into(),
                ..Default::default()
            },
        };
        let _ = unsafe { DwmUpdateThumbnailProperties(t.handle, &props) };
        t.applied = want;
    }

    /// Whether the registered thumbnail shows DWM's no-preview placeholder.
    /// The query is a round trip to DWM: 50 µs for a window with content, about 1 ms when DWM has
    /// to make the placeholder. So it is asked once per window (`ThumbSet::placeholders`) and
    /// again only when that window announces itself (`recheck`).
    fn placeholder_at(handle: isize, src: isize, rect: Rect) -> bool {
        let Ok(size) = (unsafe { DwmQueryThumbnailSourceSize(handle) }) else {
            return false;
        };
        let placeholder = is_placeholder((size.cx, size.cy), rect);
        if placeholder && std::env::var_os("LB_LOG_THUMBS").is_some() {
            println!(
                "thumbnail of 0x{src:X} {} is DWM's placeholder (source {}x{}, window {}x{}): hidden",
                windows_set::class_name(src),
                size.cx,
                size.cy,
                rect.width(),
                rect.height()
            );
        }
        placeholder
    }

    /// Makes the registered thumbnails the list `entries` (bottom to top). The longest common
    /// bottom part is kept (only its layout is updated); the rest is unregistered and
    /// registered again in order, so the draw order follows the z-order. `posing` gives the poses of
    /// the windows that are being animated. Returns how many thumbnails were (re)registered.
    pub fn apply(&mut self, entries: &[WinEntry], posing: &Posing) -> usize {
        let current: Vec<isize> = self.thumbs.iter().map(|t| t.src).collect();
        let wanted: Vec<isize> = entries.iter().map(|e| e.hwnd).collect();
        let keep = common_bottom(&current, &wanted);
        for t in self.thumbs.drain(keep..) {
            let _ = unsafe { DwmUnregisterThumbnail(t.handle) };
        }
        let mut registered = 0;
        for e in &entries[keep..] {
            match unsafe { DwmRegisterThumbnail(hwnd(self.dest), hwnd(e.hwnd)) } {
                Ok(handle) => {
                    // A window found to have no content stays so until it announces itself (a
                    // leaving window is not asked: it may be gone).
                    let placeholder = self.placeholders.contains(&e.hwnd)
                        || (!posing.leaving(e.hwnd) && Self::placeholder_at(handle, e.hwnd, e.rect));
                    if placeholder {
                        self.placeholders.insert(e.hwnd);
                    }
                    self.thumbs.push(Thumb {
                        src: e.hwnd,
                        handle,
                        rect: e.rect,
                        placeholder,
                        opacity: 255,
                        margin: shadow_margin(96),
                        dpi_scale: 1.0,
                        animated: false,
                        pose: None,
                        applied: Applied::Never,
                    });
                    registered += 1;
                }
                Err(_) => self.refused += 1,
            }
        }
        // Entries that were refused leave the lists different lengths; update by window. A
        // thumbnail is told something only when the layout it results in changed.
        for i in 0..self.thumbs.len() {
            let src = self.thumbs[i].src;
            let Some(e) = entries.iter().find(|e| e.hwnd == src) else {
                continue;
            };
            let leaving = posing.leaving(src);
            let t = &mut self.thumbs[i];
            t.rect = e.rect;
            if !leaving {
                t.opacity = layered_opacity(src);
                t.margin = window_margin(src);
                t.dpi_scale = dpi_scale(src);
                t.animated = animates(src);
            }
            t.pose = posing.pose(src);
            self.lay_out(i);
        }
        // Windows that left the list are forgotten (their handle may be reused).
        self.placeholders.retain(|h| entries.iter().any(|e| e.hwnd == *h));
        registered
    }

    /// The poses changed (an animation tick): lays out again every thumbnail whose pose differs from
    /// the one it has. Returns how many changed.
    pub fn update_poses(&mut self, posing: &Posing) -> usize {
        let mut changed = 0;
        for i in 0..self.thumbs.len() {
            let pose = posing.pose(self.thumbs[i].src);
            if pose != self.thumbs[i].pose {
                self.thumbs[i].pose = pose;
                self.lay_out(i);
                changed += 1;
            }
        }
        changed
    }

    /// Unregisters the thumbnail of `src` and leaves the others (and their draw order) as they are.
    /// False when there is none.
    pub fn remove(&mut self, src: isize) -> bool {
        let Some(i) = self.thumbs.iter().position(|t| t.src == src) else {
            return false;
        };
        let t = self.thumbs.remove(i);
        let _ = unsafe { DwmUnregisterThumbnail(t.handle) };
        self.placeholders.remove(&src);
        true
    }

    /// The window `src` announced itself (shown, moved, uncloaked): if its thumbnail was hidden
    /// as a placeholder, ask again whether it has content now.
    pub fn recheck(&mut self, src: isize) {
        if !self.placeholders.contains(&src) {
            return;
        }
        let Some(i) = self.thumbs.iter().position(|t| t.src == src) else {
            return;
        };
        let (handle, rect) = (self.thumbs[i].handle, self.thumbs[i].rect);
        if !Self::placeholder_at(handle, src, rect) {
            self.placeholders.remove(&src);
            self.thumbs[i].placeholder = false;
            self.lay_out(i);
        }
    }

    /// A window of the set moved or resized: lay its thumbnail out again. False when the
    /// window is not in the set.
    pub fn move_window(&mut self, src: isize, rect: Rect) -> bool {
        let Some(i) = self.thumbs.iter().position(|t| t.src == src) else {
            return false;
        };
        if self.thumbs[i].rect != rect {
            self.thumbs[i].rect = rect;
            self.lay_out(i);
        }
        true
    }

    pub fn clear(&mut self) {
        for t in self.thumbs.drain(..) {
            let _ = unsafe { DwmUnregisterThumbnail(t.handle) };
        }
    }
}

impl Drop for ThumbSet {
    fn drop(&mut self) {
        self.clear();
    }
}

/// The tree under the desktop windows (`Progman`, `WorkerW`), for the LB2 desktop gate.
pub fn desktop_tree() -> Vec<String> {
    use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetWindowRect};
    let mut lines = Vec::new();
    for h in windows_set::top_level_windows() {
        let class = windows_set::class_name(h);
        if class != "Progman" && class != "WorkerW" {
            continue;
        }
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(HWND(h as *mut c_void), &mut r) };
        lines.push(format!(
            "top-level 0x{h:X} {class} ({},{})-({},{}) visible {} cloaked {}",
            r.left,
            r.top,
            r.right,
            r.bottom,
            unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(HWND(h as *mut c_void)) }.as_bool(),
            windows_set::is_cloaked(h)
        ));
        unsafe extern "system" fn add(
            child: HWND,
            lparam: windows::Win32::Foundation::LPARAM,
        ) -> windows::core::BOOL {
            // Safety: `lparam` is the `&mut Vec<isize>` of `desktop_tree`.
            let list = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
            list.push(child.0 as isize);
            windows::core::BOOL(1)
        }
        let mut children: Vec<isize> = Vec::new();
        let _ = unsafe {
            EnumChildWindows(
                Some(HWND(h as *mut c_void)),
                Some(add),
                windows::Win32::Foundation::LPARAM(&mut children as *mut Vec<isize> as isize),
            )
        };
        for c in children {
            let mut cr = RECT::default();
            let _ = unsafe { GetWindowRect(HWND(c as *mut c_void), &mut cr) };
            lines.push(format!(
                "    child 0x{c:X} {} ({},{})-({},{})",
                windows_set::class_name(c),
                cr.left,
                cr.top,
                cr.right,
                cr.bottom
            ));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    fn region() -> Region {
        Region {
            x: 100,
            y: 50,
            w: 400,
            h: 100,
        }
    }

    #[test]
    fn without_a_margin_a_window_inside_the_region_maps_one_to_one() {
        let (src, dst) = layout_thumbnail(r(150, 60, 300, 140), Margin::ZERO, region()).unwrap();
        assert_eq!(src, r(0, 0, 150, 80));
        assert_eq!(dst, r(50, 10, 200, 90));
    }

    #[test]
    fn the_source_is_negative_on_the_left_and_top_and_past_the_window_on_the_right_and_bottom() {
        let m = Margin { left: 48, top: 16, right: 48, bottom: 88 };
        let (src, dst) = layout_thumbnail(r(150, 60, 300, 140), m, region()).unwrap();
        assert_eq!(src, r(-48, -16, 198, 168));
        // The destination is the grown rectangle in mirror coordinates, same size as the source.
        assert_eq!(dst, r(2, -6, 248, 178));
        assert_eq!((src.width(), src.height()), (dst.width(), dst.height()));
    }

    #[test]
    fn a_window_sticking_out_keeps_its_whole_rectangle_and_leaves_the_clipping_to_dwm() {
        let region = Region { x: 0, y: 0, w: 200, h: 50 };
        // Starts 30 px left of the region and ends 100 px below it: the destination is
        // partly negative and partly past the mirror, the source is the whole window.
        let (src, dst) = layout_thumbnail(r(-30, 10, 120, 150), Margin::ZERO, region).unwrap();
        assert_eq!(src, r(0, 0, 150, 140));
        assert_eq!(dst, r(-30, 10, 120, 150));
    }

    #[test]
    fn only_a_shadow_in_the_region_is_enough() {
        let region = Region { x: 0, y: 0, w: 200, h: 50 };
        let m = Margin { left: 48, top: 16, right: 48, bottom: 88 };
        // The window starts 10 px below the region: its top shadow (16 px) reaches 6 rows in.
        let (src, dst) = layout_thumbnail(r(20, 60, 120, 200), m, region).unwrap();
        assert_eq!(src.top, -16);
        assert_eq!(dst.top, 44);
        // 17 px below: out of reach. A window left of the region whose right shadow (48 px)
        // reaches in, and one whose shadow stops short.
        assert!(layout_thumbnail(r(20, 67, 120, 200), m, region).is_none());
        assert!(layout_thumbnail(r(-100, 0, -40, 50), m, region).is_some());
        assert!(layout_thumbnail(r(-100, 0, -48, 50), m, region).is_none());
        // Below the window: its bottom shadow (88 px) falls into a region under it.
        let under = Region { x: 0, y: 200, w: 200, h: 50 };
        assert!(layout_thumbnail(r(20, 10, 120, 150), m, under).is_some());
        assert!(layout_thumbnail(r(20, 10, 120, 110), m, under).is_none());
    }

    #[test]
    fn a_window_outside_the_region_has_no_thumbnail() {
        let region = Region { x: 0, y: 0, w: 200, h: 50 };
        assert!(layout_thumbnail(r(0, 50, 100, 100), Margin::ZERO, region).is_none());
        assert!(layout_thumbnail(r(-100, 0, 0, 50), Margin::ZERO, region).is_none());
    }

    #[test]
    fn a_posed_window_keeps_its_source_and_scales_its_destination_about_the_anchor() {
        let m = Margin { left: 48, top: 40, right: 48, bottom: 88 };
        let window = r(200, 100, 400, 300);
        let (src, plain) = layout_thumbnail(window, m, region()).unwrap();
        // The identity pose is the plain layout.
        let identity = Pose::scaled(1.0, (250.0, 120.0), 1.0);
        assert_eq!(layout_posed(window, m, region(), Some(&identity)), Some((src, plain)));
        // Half size about the top-left of the grown rectangle (152, 60): the same source, a
        // destination of half the size whose corner stays put.
        let half = Pose::scaled(0.5, (152.0, 60.0), 1.0);
        let (src2, dst2) = layout_posed(window, m, region(), Some(&half)).unwrap();
        assert_eq!(src2, src);
        assert_eq!((dst2.left, dst2.top), (152 - 100, 60 - 50));
        assert_eq!((dst2.width(), dst2.height()), (148, 164));
        // Scaled out of the region: no thumbnail (the plain window reaches it).
        let gone = Pose::scaled(0.01, (-5000.0, -5000.0), 1.0);
        assert!(layout_posed(window, m, region(), Some(&gone)).is_none());
    }

    #[test]
    fn a_rebuild_that_would_register_a_leaving_window_again_is_seen() {
        let leaving = |h: isize| h == 3;
        // The same order, or only windows above it changing: its thumbnail stays registered.
        assert!(!drops_leaving(&[1, 2, 3], &[1, 2, 3], leaving));
        assert!(!drops_leaving(&[1, 2, 3], &[1, 2, 3, 4], leaving));
        assert!(!drops_leaving(&[1, 2, 3, 5], &[1, 2, 3, 6], leaving));
        // A window that was raised under it (closing the foreground window activates the next one): the
        // common bottom ends before the leaving window, which would be unregistered and registered again.
        assert!(drops_leaving(&[1, 2, 3], &[2, 1, 3], leaving));
        assert!(drops_leaving(&[1, 2, 3], &[1, 3], leaving));
        assert!(drops_leaving(&[1, 2, 3], &[], leaving));
        // Nothing leaving: any change is fine.
        assert!(!drops_leaving(&[1, 2, 3], &[2, 1], |_| false));
    }

    #[test]
    fn the_no_preview_placeholder_is_told_from_a_real_window() {
        let big = r(0, 0, 16, 16);
        assert!(is_placeholder((200, 109), big));
        // Real windows report their own size (less the invisible border).
        assert!(!is_placeholder((2560, 1392), r(-8, -8, 2568, 1400)));
        assert!(!is_placeholder((16, 16), big));
        // A genuine 200x109 window (or one whose frame is that size) is not hidden.
        assert!(!is_placeholder((200, 109), r(0, 0, 200, 109)));
        assert!(!is_placeholder((200, 109), r(0, 0, 214, 117)));
    }
}
