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
        DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
        DWM_THUMBNAIL_PROPERTIES,
    },
};

use crate::{
    layout::Region,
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
}

/// The thumbnails of one mirror window, bottom to top.
pub struct ThumbSet {
    dest: isize,
    region: Region,
    thumbs: Vec<Thumb>,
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
/// covers `region`: the part of the window inside the region, in window and in mirror
/// coordinates. `None` when the window does not touch the region.
pub fn layout_thumbnail(window: Rect, region: Region) -> Option<(Rect, Rect)> {
    let inside = window.intersect(&Rect::of_region(region))?;
    let source = Rect {
        left: inside.left - window.left,
        top: inside.top - window.top,
        right: inside.right - window.left,
        bottom: inside.bottom - window.top,
    };
    let dest = Rect {
        left: inside.left - region.x,
        top: inside.top - region.y,
        right: inside.right - region.x,
        bottom: inside.bottom - region.y,
    };
    Some((source, dest))
}

impl ThumbSet {
    pub fn new(dest: isize, region: Region) -> Self {
        Self {
            dest,
            region,
            thumbs: Vec::new(),
            refused: 0,
        }
    }

    pub fn set_region(&mut self, region: Region) {
        self.region = region;
    }

    pub fn contains(&self, src: isize) -> bool {
        self.thumbs.iter().any(|t| t.src == src)
    }

    fn lay_out(&self, handle: isize, rect: Rect) {
        let props = match layout_thumbnail(rect, self.region) {
            Some((source, dest)) => DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_OPACITY | DWM_TNP_VISIBLE,
                rcDestination: rect_of(dest),
                rcSource: rect_of(source),
                opacity: 255,
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
            },
            None => DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_VISIBLE,
                fVisible: false.into(),
                ..Default::default()
            },
        };
        let _ = unsafe { DwmUpdateThumbnailProperties(handle, &props) };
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
                    self.lay_out(handle, e.rect);
                    self.thumbs.push(Thumb {
                        src: e.hwnd,
                        handle,
                        rect: e.rect,
                    });
                    registered += 1;
                }
                Err(_) => self.refused += 1,
            }
        }
        // Entries that were refused leave the lists different lengths; update by window.
        let handles: Vec<(isize, isize, Rect)> = self
            .thumbs
            .iter()
            .map(|t| (t.src, t.handle, t.rect))
            .collect();
        for (src, handle, old) in handles {
            if let Some(e) = entries.iter().find(|e| e.hwnd == src) {
                if e.rect != old {
                    self.lay_out(handle, e.rect);
                    if let Some(t) = self.thumbs.iter_mut().find(|t| t.src == src) {
                        t.rect = e.rect;
                    }
                }
            }
        }
        registered
    }

    /// A window of the set moved or resized: lay its thumbnail out again. False when the
    /// window is not in the set.
    pub fn move_window(&mut self, src: isize, rect: Rect) -> bool {
        let Some(i) = self.thumbs.iter().position(|t| t.src == src) else {
            return false;
        };
        if self.thumbs[i].rect != rect {
            let handle = self.thumbs[i].handle;
            self.lay_out(handle, rect);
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
        if self.set.contains(h) {
            // Still touching the region: two rectangles. Otherwise the list changes.
            if rect.intersect(&clip).is_some() {
                self.set.move_window(h, rect);
                self.shared.stats.moves.fetch_add(1, Ordering::Relaxed);
            } else {
                self.rebuild();
            }
        } else if rect.intersect(&clip).is_some() {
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

    #[test]
    fn a_window_inside_the_region_maps_one_to_one() {
        let region = Region {
            x: 100,
            y: 50,
            w: 400,
            h: 100,
        };
        let (src, dst) = layout_thumbnail(r(150, 60, 300, 140), region).unwrap();
        assert_eq!(src, r(0, 0, 150, 80));
        assert_eq!(dst, r(50, 10, 200, 90));
    }

    #[test]
    fn a_window_sticking_out_is_clipped_on_both_sides() {
        let region = Region {
            x: 0,
            y: 0,
            w: 200,
            h: 50,
        };
        // Starts 30 px left of the region and ends 100 px below it.
        let (src, dst) = layout_thumbnail(r(-30, 10, 120, 150), region).unwrap();
        assert_eq!(src, r(30, 0, 150, 40));
        assert_eq!(dst, r(0, 10, 120, 50));
        assert_eq!(src.width(), dst.width());
        assert_eq!(src.height(), dst.height());
    }

    #[test]
    fn a_window_outside_the_region_has_no_thumbnail() {
        let region = Region {
            x: 0,
            y: 0,
            w: 200,
            h: 50,
        };
        assert!(layout_thumbnail(r(0, 50, 100, 100), region).is_none());
        assert!(layout_thumbnail(r(-100, 0, 0, 50), region).is_none());
    }
}
