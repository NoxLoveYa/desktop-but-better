//! M2, the thumbnail mirror: the mirror window holds one DWM thumbnail
//! (`DwmRegisterThumbnail`) per window behind the region, at 1:1, in z-order.
//!
//! [`ThumbSet`] is the thumbnails of one mirror window: it diffs a window list (`windows_set::
//! behind`, bottom to top) against what is registered, registers the thumbnails of the
//! windows that changed (DWM draws them in registration order: the first one registered is the
//! bottom one, see the README) and sets `rcSource` / `rcDestination` so each window lands at
//! its screen position minus the region origin, clipped to the region.
//!
//! [`ThumbTracker`] runs it on the WinEvent thread (`windows_set::WinEventWatcher`): every
//! structural event rebuilds the list (cheap: an `EnumWindows` and a diff), a location change of
//! a window already in the set only updates its two rectangles. Nothing runs between events.

use std::{
    collections::HashSet,
    ffi::c_void,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
    time::Instant,
};

use windows::Win32::{
    Foundation::{RECT, HWND},
    Graphics::Dwm::{
        DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
        DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES,
    },
};

use crate::{
    layout::Region,
    shadow_margin::{reach, window_margin, Margin},
    window_detail::layered_opacity,
    windows_set::{self, behind, hwnd, Event, Kind, Rect, WinEntry},
};

const DWM_TNP_RECTDESTINATION: u32 = 0x1;
const DWM_TNP_RECTSOURCE: u32 = 0x2;
const DWM_TNP_OPACITY: u32 = 0x4;
const DWM_TNP_VISIBLE: u32 = 0x8;

struct Thumb {
    src: isize,
    handle: isize,
    /// The window rectangle the thumbnail was last laid out for.
    rect: Rect,
    /// DWM showed its no-preview placeholder for this window: the thumbnail is hidden.
    placeholder: bool,
    /// The layered opacity the thumbnail was last laid out with.
    opacity: u8,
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
pub fn layout_thumbnail(window: Rect, margin: Margin, region: Region) -> Option<(Rect, Rect)> {
    let grown = margin.grow(window);
    grown.intersect(&Rect::of_region(region))?;
    let source = Rect {
        left: -margin.left,
        top: -margin.top,
        right: window.width() + margin.right,
        bottom: window.height() + margin.bottom,
    };
    let dest = Rect {
        left: grown.left - region.x,
        top: grown.top - region.y,
        right: grown.right - region.x,
        bottom: grown.bottom - region.y,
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

    pub fn set_region(&mut self, region: Region) {
        self.region = region;
    }

    pub fn contains(&self, src: isize) -> bool {
        self.thumbs.iter().any(|t| t.src == src)
    }

    /// Sets a thumbnail's rectangles, opacity and visibility. Hidden when the grown window
    /// misses the region or the window has no content of its own (`placeholder`).
    fn lay_out(&self, src: isize, handle: isize, rect: Rect, placeholder: bool) {
        let layout = layout_thumbnail(rect, window_margin(src), self.region);
        let props = match layout {
            Some((source, dest)) if !placeholder => DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_OPACITY | DWM_TNP_VISIBLE,
                rcDestination: rect_of(dest),
                rcSource: rect_of(source),
                // A layered window with LWA_ALPHA is composed at that opacity on the monitor;
                // its thumbnail would be drawn at full opacity.
                opacity: layered_opacity(src),
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
            },
            _ => DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_VISIBLE,
                fVisible: false.into(),
                ..Default::default()
            },
        };
        let _ = unsafe { DwmUpdateThumbnailProperties(handle, &props) };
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
    /// bottom part is kept (only its rectangles are updated); the rest is unregistered and
    /// registered again in order, so the draw order follows the z-order. Returns how many
    /// thumbnails were (re)registered.
    pub fn apply(&mut self, entries: &[WinEntry]) -> usize {
        let keep = self
            .thumbs
            .iter()
            .zip(entries)
            .take_while(|(t, e)| t.src == e.hwnd)
            .count();
        for t in self.thumbs.drain(keep..) {
            let _ = unsafe { DwmUnregisterThumbnail(t.handle) };
        }
        let mut registered = 0;
        for e in &entries[keep..] {
            match unsafe { DwmRegisterThumbnail(hwnd(self.dest), hwnd(e.hwnd)) } {
                Ok(handle) => {
                    // A window found to have no content stays so until it announces itself.
                    let placeholder = self.placeholders.contains(&e.hwnd)
                        || Self::placeholder_at(handle, e.hwnd, e.rect);
                    if placeholder {
                        self.placeholders.insert(e.hwnd);
                    }
                    self.lay_out(e.hwnd, handle, e.rect, placeholder);
                    self.thumbs.push(Thumb {
                        src: e.hwnd,
                        handle,
                        rect: e.rect,
                        placeholder,
                        opacity: layered_opacity(e.hwnd),
                    });
                    registered += 1;
                }
                Err(_) => self.refused += 1,
            }
        }
        // Entries that were refused leave the lists different lengths; update by window. A
        // thumbnail is laid out again only when something it depends on changed (an unchanged
        // update would still make DWM produce a mirror frame): the rectangle or the layered
        // opacity.
        for i in 0..self.thumbs.len() {
            let Some(e) = entries.iter().find(|e| e.hwnd == self.thumbs[i].src) else {
                continue;
            };
            let opacity = layered_opacity(e.hwnd);
            let t = &self.thumbs[i];
            if e.rect != t.rect || opacity != t.opacity {
                let (handle, placeholder) = (t.handle, t.placeholder);
                self.lay_out(e.hwnd, handle, e.rect, placeholder);
                let t = &mut self.thumbs[i];
                (t.rect, t.opacity) = (e.rect, opacity);
            }
        }
        // Windows that left the list are forgotten (their handle may be reused).
        self.placeholders.retain(|h| entries.iter().any(|e| e.hwnd == *h));
        registered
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
            self.lay_out(src, handle, rect, false);
        }
    }

    /// A window of the set moved or resized: lay its thumbnail out again. False when the
    /// window is not in the set.
    pub fn move_window(&mut self, src: isize, rect: Rect) -> bool {
        let Some(i) = self.thumbs.iter().position(|t| t.src == src) else {
            return false;
        };
        if self.thumbs[i].rect != rect {
            let (handle, placeholder) = (self.thumbs[i].handle, self.thumbs[i].placeholder);
            self.lay_out(src, handle, rect, placeholder);
            self.thumbs[i].rect = rect;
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

/// Counters the tracker keeps, printed when the source stops.
#[derive(Debug, Default)]
pub struct TrackerStats {
    pub rebuilds: AtomicU64,
    pub registered: AtomicU64,
    pub moves: AtomicU64,
    pub ignored_moves: AtomicU64,
    /// Nanoseconds spent in the handler (rebuilds and moves), thread CPU is in the idle test.
    pub busy_ns: AtomicU64,
}

/// Commands posted to the tracker's thread.
pub const CMD_REBUILD: usize = 1;
pub const CMD_REGION: usize = 2;
/// Option B (LB4): drop every thumbnail and ignore window events until `CMD_RESUME`. Acknowledged
/// through [`TrackerShared::ack`].
pub const CMD_PAUSE: usize = 3;
/// Leave option B: register the thumbnails again. Acknowledged through [`TrackerShared::ack`].
pub const CMD_RESUME: usize = 4;

/// What the tracker shares with the source on the UI thread.
pub struct TrackerShared {
    pub region: Mutex<Region>,
    pub stats: TrackerStats,
    /// The window list of the last rebuild, for the log.
    pub last_list: Mutex<Vec<WinEntry>>,
    /// Count of `CMD_PAUSE` / `CMD_RESUME` commands the tracker has finished.
    pub ack: (Mutex<u64>, Condvar),
}

impl TrackerShared {
    pub fn new(region: Region) -> Self {
        Self {
            region: Mutex::new(region),
            stats: TrackerStats::default(),
            last_list: Mutex::new(Vec::new()),
            ack: (Mutex::new(0), Condvar::new()),
        }
    }

    /// Waits until `count` pause / resume commands are done (at most `timeout`).
    pub fn wait_ack(&self, count: u64, timeout: std::time::Duration) -> bool {
        let guard = self.ack.0.lock().unwrap_or_else(|p| p.into_inner());
        let (guard, _) = self
            .ack
            .1
            .wait_timeout_while(guard, timeout, |done| *done < count)
            .unwrap_or_else(|p| p.into_inner());
        *guard >= count
    }

    fn acknowledge(&self) {
        *self.ack.0.lock().unwrap_or_else(|p| p.into_inner()) += 1;
        self.ack.1.notify_all();
    }
}

/// The WinEvent handler: owns the thumbnails.
pub struct ThumbTracker {
    set: ThumbSet,
    mirror: isize,
    own: Vec<isize>,
    shared: Arc<TrackerShared>,
    /// Option B: no thumbnails, events ignored.
    paused: bool,
}

impl ThumbTracker {
    pub fn new(
        mirror: isize,
        own: Vec<isize>,
        region: Region,
        shared: Arc<TrackerShared>,
    ) -> Self {
        let mut t = Self {
            set: ThumbSet::new(mirror, region),
            mirror,
            own,
            shared,
            paused: false,
        };
        t.rebuild();
        t
    }

    fn region(&self) -> Region {
        self.set.region
    }

    pub fn rebuild(&mut self) {
        let list = behind(self.mirror, self.region(), &self.own);
        let registered = self.set.apply(&list);
        let s = &self.shared.stats;
        s.rebuilds.fetch_add(1, Ordering::Relaxed);
        s.registered.fetch_add(registered as u64, Ordering::Relaxed);
        *self.shared.last_list.lock().unwrap_or_else(|p| p.into_inner()) = list;
    }

    pub fn handle(&mut self, event: Event) {
        let started = Instant::now();
        match event {
            Event::Command(CMD_REBUILD) if !self.paused => self.rebuild(),
            Event::Command(CMD_REGION) => {
                let region = *self.shared.region.lock().unwrap_or_else(|p| p.into_inner());
                self.set.set_region(region);
                if !self.paused {
                    self.rebuild();
                }
            }
            Event::Command(CMD_PAUSE) => {
                self.paused = true;
                self.set.clear();
                self.shared.acknowledge();
            }
            Event::Command(CMD_RESUME) => {
                self.paused = false;
                self.rebuild();
                self.shared.acknowledge();
            }
            Event::Command(_) => {}
            Event::Window { .. } if self.paused => {}
            Event::Window { kind, hwnd } => {
                if self.own.contains(&hwnd) || hwnd == self.mirror {
                    return;
                }
                // A window that was hidden for having no content may have some now.
                self.set.recheck(hwnd);
                if kind.is_structural() {
                    self.rebuild();
                } else if kind == Kind::Location {
                    self.on_location(hwnd);
                }
            }
        }
        self.shared
            .stats
            .busy_ns
            .fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
    }

    fn on_location(&mut self, h: isize) {
        let Some(rect) = windows_set::window_rect(h) else {
            return;
        };
        let clip = Rect::of_region(self.region());
        // The shadow counts as part of the window.
        let touches = reach(h, rect).intersect(&clip).is_some();
        if self.set.contains(h) {
            // Still touching the region: two rectangles. Otherwise the list changes.
            if touches {
                self.set.move_window(h, rect);
                self.shared.stats.moves.fetch_add(1, Ordering::Relaxed);
            } else {
                self.rebuild();
            }
        } else if touches {
            // A window that was elsewhere now reaches the region.
            self.rebuild();
        } else {
            self.shared.stats.ignored_moves.fetch_add(1, Ordering::Relaxed);
        }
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
