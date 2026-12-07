//! [`ThumbSet`]: the DWM thumbnails (`DwmRegisterThumbnail`) of one mirror window, one per window
//! behind the region, in z-order.
//!
//! It diffs a window list ([`behind`](super::windows_set::behind), bottom to top) against what is
//! registered, registers the thumbnails of the windows that changed (DWM draws them in
//! registration order: the first one registered is the bottom one) and sets `rcSource` /
//! `rcDestination` / opacity so each window lands at its screen position minus the region origin,
//! with its DWM shadow (the grown source, see [`layout_thumbnail`]). A window that is being
//! animated ([`anim`](super::anim)) is laid out scaled and faded by its [`Pose`]; the
//! [`Posing`] says which pose each window has.
//!
//! DWM is told something only when the layout it results in changed: an unchanged update would
//! still make DWM produce a mirror frame.
//!
//! A window the occlusion cull hides ([`WinEntry::culled`]) stays registered, in its place of the z-order, with its
//! thumbnail not visible: DWM makes no mirror frame for a hidden thumbnail whose source repaints (measured, 7.3 of
//! `docs/gpu-pass.md`), and what uncovers the window is a property update, not a new registration that would drop the
//! thumbnails above it.

use std::{collections::HashSet, sync::Arc};

use windows::Win32::{
    Foundation::RECT,
    Graphics::Dwm::{
        DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
        DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES,
    },
};

use super::{
    anim::{eligibility::animates, Animator, Pose},
    fidelity::{hwnd, is_bigger_than_window, is_placeholder, layered_opacity},
    geometry::{layout_thumbnail, shadow_margin, Margin, Rect, Region},
    windows_set::{window_dpi, window_margin, WinEntry},
};

mod gauge;
mod order;

pub use gauge::{readings, set_enabled, ThumbReading};
use order::common_bottom;
pub use order::drops_leaving;

const DWM_TNP_RECTDESTINATION: u32 = 0x1;
const DWM_TNP_RECTSOURCE: u32 = 0x2;
const DWM_TNP_OPACITY: u32 = 0x4;
const DWM_TNP_VISIBLE: u32 = 0x8;

/// What DWM was last told about a thumbnail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Applied {
    Never,
    Hidden,
    Shown {
        source: Rect,
        dest: Rect,
        opacity: u8,
    },
}

struct Thumb {
    src: isize,
    handle: isize,
    /// The window rectangle the thumbnail was last laid out for.
    rect: Rect,
    /// DWM showed its no-preview placeholder for this window: the thumbnail is hidden.
    placeholder: bool,
    /// The occlusion cull hides this window ([`WinEntry::culled`]): the thumbnail stays registered but is not visible.
    culled: bool,
    /// The layered opacity the thumbnail was last laid out with.
    opacity: u8,
    /// The shadow margin of the window's DPI, and `dpi / 96`: read while the window is alive, kept
    /// for a window that is leaving (a destroyed window has no DPI).
    margin: Margin,
    dpi_scale: f32,
    /// DWM animates this window ([`animates`]), read while the window is alive.
    animated: bool,
    /// The pose of the running animation, `None` for a window at rest.
    pose: Option<Pose>,
    applied: Applied,
}

/// The poses to lay the thumbnails out with: the animator asked at one time (the time of the frame
/// the update shows in), or none.
pub struct Posing<'a> {
    animator: Option<&'a Animator>,
    at: i64,
}

impl<'a> Posing<'a> {
    /// No window is animated.
    pub fn none() -> Self {
        Self {
            animator: None,
            at: 0,
        }
    }

    /// The poses `animator` gives for an update that shows at `at` ([`clock::qpc_100ns`] units).
    ///
    /// [`clock::qpc_100ns`]: crate::clock::qpc_100ns
    pub fn at(animator: &'a Animator, at: i64) -> Self {
        Self {
            animator: Some(animator),
            at,
        }
    }

    fn pose(&self, h: isize) -> Option<Pose> {
        self.animator.and_then(|a| a.pose_of(h, self.at))
    }

    /// The window is leaving (hidden or destroyed): its styles, DPI and layered attributes cannot
    /// be read from it any more.
    fn leaving(&self, h: isize) -> bool {
        self.animator.is_some_and(|a| a.is_exiting(h))
    }
}

/// What the tracker needs to know about one registered thumbnail.
#[derive(Clone, Copy, Debug)]
pub struct ThumbInfo {
    /// The window rectangle it was last laid out for.
    pub rect: Rect,
    /// `dpi / 96` of the window.
    pub dpi_scale: f32,
    /// DWM animates this window.
    pub animated: bool,
}

/// The thumbnails of one mirror window, bottom to top.
pub struct ThumbSet {
    dest: isize,
    region: Region,
    shadows: bool,
    thumbs: Vec<Thumb>,
    /// Windows in the list whose thumbnail is DWM's no-preview placeholder (hidden).
    placeholders: HashSet<isize>,
    /// Registrations DWM refused (the window cannot be thumbnailed).
    pub refused: u64,
    /// The numbers of this set for the trace ([`readings`]).
    gauge: Arc<gauge::Gauge>,
}

fn rect_of(r: Rect) -> RECT {
    RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// [`layout_thumbnail`] for a window that may be animated: the grown rectangle scaled by the pose
/// about its anchor (the window and its shadow scale together) is the destination, and the source
/// is the grown window with each end moved by a few pixels ([`Pose::fit`]), so DWM scales the
/// thumbnail and the window's edges land to a fraction of a pixel. `None` when the scaled rectangle
/// does not touch the region.
pub fn layout_posed(
    window: Rect,
    margin: Margin,
    region: Region,
    pose: Option<&Pose>,
) -> Option<(Rect, Rect)> {
    let Some(pose) = pose else {
        return layout_thumbnail(window, margin, region);
    };
    let (source, shown) = pose.fit(window, margin);
    shown.intersect(&region.rect())?;
    let dest = Rect {
        left: shown.left - region.x,
        top: shown.top - region.y,
        right: shown.right - region.x,
        bottom: shown.bottom - region.y,
    };
    Some((source, dest))
}

/// `dpi / 96` of a window (a DPI of 0, a window that is gone, counts as 96).
pub(super) fn dpi_scale(src: isize) -> f32 {
    match window_dpi(src) {
        0 => 1.0,
        dpi => dpi as f32 / 96.0,
    }
}

impl ThumbSet {
    /// An empty set that draws into the window `dest` (`HWND` as an integer), which covers
    /// `region`. `shadows`: grow the sources by the shadow margin.
    pub fn new(dest: isize, region: Region, shadows: bool) -> Self {
        Self {
            dest,
            region,
            shadows,
            thumbs: Vec::new(),
            placeholders: HashSet::new(),
            refused: 0,
            gauge: gauge::Gauge::register(dest),
        }
    }

    /// Tells the trace what DWM composes for this set now: the thumbnails it was last told to show. Nothing without
    /// `DBB_TRACE`.
    fn publish(&self) {
        if !gauge::enabled() {
            return;
        }
        let area = |r: Rect| {
            u64::try_from(r.width()).unwrap_or(0) * u64::try_from(r.height()).unwrap_or(0)
        };
        self.gauge.set(
            self.thumbs.len(),
            self.thumbs.iter().filter_map(|t| match t.applied {
                Applied::Shown { source, dest, .. } => Some((area(source), area(dest))),
                _ => None,
            }),
        );
    }

    /// The region the set lays out for.
    pub fn region(&self) -> Region {
        self.region
    }

    /// The region the mirror window covers now; the next [`apply`](Self::apply) lays out for it.
    pub fn set_region(&mut self, region: Region) {
        self.region = region;
    }

    /// True when `src` has a thumbnail in the set.
    pub fn contains(&self, src: isize) -> bool {
        self.thumbs.iter().any(|t| t.src == src)
    }

    /// True when the thumbnail of `src` is hidden as DWM's no-preview placeholder: the mirror shows nothing of it.
    pub fn is_placeholder(&self, src: isize) -> bool {
        self.placeholders.contains(&src)
    }

    /// The windows whose thumbnails are registered, bottom to top.
    pub fn windows(&self) -> impl Iterator<Item = isize> + '_ {
        self.thumbs.iter().map(|t| t.src)
    }

    /// How many thumbnails are registered.
    pub fn len(&self) -> usize {
        self.thumbs.len()
    }

    /// True when no thumbnail is registered.
    pub fn is_empty(&self) -> bool {
        self.thumbs.is_empty()
    }

    /// Whether `apply(entries, ..)` would unregister the thumbnail of a window `leaving` says is
    /// leaving ([`drops_leaving`]).
    pub fn would_drop_leaving(
        &self,
        entries: &[WinEntry],
        leaving: impl Fn(isize) -> bool,
    ) -> bool {
        let current: Vec<isize> = self.windows().collect();
        let wanted: Vec<isize> = entries.iter().map(|e| e.hwnd).collect();
        drops_leaving(&current, &wanted, leaving)
    }

    /// True when `src` has a thumbnail that is registered but hidden by the occlusion cull.
    pub fn is_culled(&self, src: isize) -> bool {
        self.thumbs.iter().any(|t| t.src == src && t.culled)
    }

    /// What is known of the thumbnail of `src`; none for a culled one: nothing of it shows, so nothing animates it.
    pub fn info(&self, src: isize) -> Option<ThumbInfo> {
        self.thumbs
            .iter()
            .find(|t| t.src == src && !t.culled)
            .map(|t| ThumbInfo {
                rect: t.rect,
                dpi_scale: t.dpi_scale,
                animated: t.animated,
            })
    }

    /// Tells DWM how thumbnail `i` looks now, unless it was told the same already. Hidden when the
    /// grown, posed window misses the region, the window has no content of its own (`placeholder`) or the occlusion cull
    /// hides it (`culled`); the thumbnail's opacity is the window's layered opacity times the pose's.
    fn lay_out(&mut self, i: usize) {
        let region = self.region;
        let t = &mut self.thumbs[i];
        let want = match layout_posed(t.rect, t.margin, region, t.pose.as_ref()) {
            Some((source, dest)) if !t.placeholder && !t.culled => {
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
            Applied::Shown {
                source,
                dest,
                opacity,
            } => DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION
                    | DWM_TNP_RECTSOURCE
                    | DWM_TNP_OPACITY
                    | DWM_TNP_VISIBLE,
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
        // SAFETY: `handle` is a live thumbnail of this set, `props` a valid description. A stale
        // handle makes the call fail, not misbehave.
        let _ = unsafe { DwmUpdateThumbnailProperties(t.handle, &props) };
        t.applied = want;
    }

    /// Whether the registered thumbnail shows DWM's no-preview placeholder. The query is a round
    /// trip to DWM: 50 us for a window with content, about 1 ms when DWM has to make the
    /// placeholder. So it is asked once per window (`placeholders`) and again only when that
    /// window announces itself ([`recheck`](Self::recheck)).
    fn placeholder_at(handle: isize, rect: Rect) -> bool {
        // SAFETY: `handle` is a live thumbnail of the set.
        let Ok(size) = (unsafe { DwmQueryThumbnailSourceSize(handle) }) else {
            return false;
        };
        let source = (size.cx, size.cy);
        is_placeholder(source, rect) || is_bigger_than_window(source, rect)
    }

    /// Makes the registered thumbnails the list `entries` (bottom to top). The windows that are not in it are
    /// unregistered one by one first (that changes no draw order, so a window that left, a culled one included, costs
    /// nothing above it); then the longest common bottom part of what is left is kept (only its layout is updated) and
    /// the rest is unregistered and registered again in order, so the draw order follows the z-order. `posing` gives
    /// the poses of the windows that are being animated. Returns how many thumbnails were (re)registered.
    pub fn apply(&mut self, entries: &[WinEntry], posing: &Posing) -> usize {
        let wanted: Vec<isize> = entries.iter().map(|e| e.hwnd).collect();
        self.thumbs.retain(|t| {
            let stays = wanted.contains(&t.src);
            if !stays {
                // SAFETY: the handle was registered by this set and is unregistered once.
                let _ = unsafe { DwmUnregisterThumbnail(t.handle) };
            }
            stays
        });
        let current: Vec<isize> = self.windows().collect();
        let keep = common_bottom(&current, &wanted);
        for t in self.thumbs.drain(keep..) {
            // SAFETY: the handle was registered by this set and is unregistered once.
            let _ = unsafe { DwmUnregisterThumbnail(t.handle) };
        }
        let mut registered = 0;
        for e in &entries[keep..] {
            // SAFETY: plain call with two window handles; failure is counted in `refused`.
            match unsafe { DwmRegisterThumbnail(hwnd(self.dest), hwnd(e.hwnd)) } {
                Ok(handle) => {
                    // A window found to have no content stays so until it announces itself (a
                    // leaving window is not asked: it may be gone). A culled one is not asked either:
                    // nothing of it shows, and the query is asked when it stops being culled.
                    let placeholder = self.placeholders.contains(&e.hwnd)
                        || (!posing.leaving(e.hwnd)
                            && !e.culled
                            && Self::placeholder_at(handle, e.rect));
                    if placeholder {
                        self.placeholders.insert(e.hwnd);
                    }
                    self.thumbs.push(Thumb {
                        src: e.hwnd,
                        handle,
                        rect: e.rect,
                        placeholder,
                        culled: e.culled,
                        opacity: 255,
                        margin: if self.shadows {
                            shadow_margin(96)
                        } else {
                            Margin::ZERO
                        },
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
        self.update_layouts(entries, posing);
        // Windows that left the list are forgotten (their handle may be reused).
        self.placeholders
            .retain(|h| entries.iter().any(|e| e.hwnd == *h));
        self.publish();
        registered
    }

    /// Lays the registered thumbnails out for `entries` without registering or unregistering any: a list that is held
    /// back still shows a window that is not culled any more in its old slot of the draw order.
    pub fn refresh(&mut self, entries: &[WinEntry], posing: &Posing) {
        self.update_layouts(entries, posing);
        self.publish();
    }

    /// Updates the thumbnails by window (a refused registration leaves the lists different lengths): rectangle, cull
    /// flag, what a visible thumbnail is laid out with, pose. A thumbnail is told something only when the layout it
    /// results in changed.
    fn update_layouts(&mut self, entries: &[WinEntry], posing: &Posing) {
        for i in 0..self.thumbs.len() {
            let src = self.thumbs[i].src;
            let Some(e) = entries.iter().find(|e| e.hwnd == src) else {
                continue;
            };
            let leaving = posing.leaving(src);
            // It was not asked while culled: the window may have no content of its own.
            if self.thumbs[i].culled
                && !e.culled
                && !leaving
                && !self.placeholders.contains(&src)
                && Self::placeholder_at(self.thumbs[i].handle, e.rect)
            {
                self.placeholders.insert(src);
                self.thumbs[i].placeholder = true;
            }
            let (shadows, t) = (self.shadows, &mut self.thumbs[i]);
            t.rect = e.rect;
            t.culled = e.culled;
            // What a culled thumbnail would be laid out with is read when it stops being culled.
            if !leaving && !e.culled {
                t.opacity = layered_opacity(src);
                t.margin = window_margin(src, shadows);
                t.dpi_scale = dpi_scale(src);
                t.animated = animates(src);
            }
            t.pose = posing.pose(src);
            self.lay_out(i);
        }
    }

    /// The poses changed (an animation tick): lays out again every thumbnail whose pose differs
    /// from the one it has. Returns how many changed.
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
        if changed > 0 {
            self.publish();
        }
        changed
    }

    /// Unregisters the thumbnail of `src` and leaves the others (and their draw order) as they
    /// are. False when there is none.
    pub fn remove(&mut self, src: isize) -> bool {
        let Some(i) = self.thumbs.iter().position(|t| t.src == src) else {
            return false;
        };
        let t = self.thumbs.remove(i);
        // SAFETY: the handle was registered by this set and is unregistered once.
        let _ = unsafe { DwmUnregisterThumbnail(t.handle) };
        self.placeholders.remove(&src);
        self.publish();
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
        if !Self::placeholder_at(handle, rect) {
            self.placeholders.remove(&src);
            self.thumbs[i].placeholder = false;
            self.lay_out(i);
            self.publish();
        }
    }

    /// A window of the set moved or resized: lay its thumbnail out again. False when the window
    /// is not in the set.
    pub fn move_window(&mut self, src: isize, rect: Rect) -> bool {
        let Some(i) = self.thumbs.iter().position(|t| t.src == src) else {
            return false;
        };
        if self.thumbs[i].rect != rect {
            self.thumbs[i].rect = rect;
            self.lay_out(i);
            self.publish();
        }
        true
    }

    /// Unregisters every thumbnail (DWM then has nothing to update for the mirror).
    pub fn clear(&mut self) {
        for t in self.thumbs.drain(..) {
            // SAFETY: the handle was registered by this set and is unregistered once.
            let _ = unsafe { DwmUnregisterThumbnail(t.handle) };
        }
        self.publish();
    }
}

impl Drop for ThumbSet {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests;
