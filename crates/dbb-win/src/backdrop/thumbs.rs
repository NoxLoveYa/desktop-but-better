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

use std::collections::HashSet;

use windows::Win32::{
    Foundation::RECT,
    Graphics::Dwm::{
        DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
        DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES,
    },
};

use super::{
    anim::{eligibility::animates, Animator, Pose},
    fidelity::{hwnd, is_placeholder, layered_opacity},
    geometry::{layout_thumbnail, shadow_margin, Margin, Rect, Region},
    windows_set::{window_dpi, window_margin, WinEntry},
};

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

/// How many thumbnails at the bottom of `current` (windows, bottom to top) `wanted` keeps: the
/// longest common prefix.
fn common_bottom(current: &[isize], wanted: &[isize]) -> usize {
    current
        .iter()
        .zip(wanted)
        .take_while(|(a, b)| a == b)
        .count()
}

/// True when making `current` into `wanted` unregisters the thumbnail of a window `leaving` says is
/// leaving (its exit animation runs): `apply` registers every thumbnail above the common bottom
/// again, and the window of a close may be destroyed by then, so DWM refuses it and the fade is
/// lost.
pub fn drops_leaving(current: &[isize], wanted: &[isize], leaving: impl Fn(isize) -> bool) -> bool {
    current[common_bottom(current, wanted)..]
        .iter()
        .any(|&h| leaving(h))
}

/// `dpi / 96` of a window (a DPI of 0, a window that is gone, counts as 96).
fn dpi_scale(src: isize) -> f32 {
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
        }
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

    /// What is known of the thumbnail of `src`.
    pub fn info(&self, src: isize) -> Option<ThumbInfo> {
        self.thumbs
            .iter()
            .find(|t| t.src == src)
            .map(|t| ThumbInfo {
                rect: t.rect,
                dpi_scale: t.dpi_scale,
                animated: t.animated,
            })
    }

    /// Tells DWM how thumbnail `i` looks now, unless it was told the same already. Hidden when the
    /// grown, posed window misses the region or the window has no content of its own
    /// (`placeholder`); the thumbnail's opacity is the window's layered opacity times the pose's.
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
        is_placeholder((size.cx, size.cy), rect)
    }

    /// Makes the registered thumbnails the list `entries` (bottom to top). The longest common
    /// bottom part is kept (only its layout is updated); the rest is unregistered and registered
    /// again in order, so the draw order follows the z-order. `posing` gives the poses of the
    /// windows that are being animated. Returns how many thumbnails were (re)registered.
    pub fn apply(&mut self, entries: &[WinEntry], posing: &Posing) -> usize {
        let current: Vec<isize> = self.windows().collect();
        let wanted: Vec<isize> = entries.iter().map(|e| e.hwnd).collect();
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
                    // leaving window is not asked: it may be gone).
                    let placeholder = self.placeholders.contains(&e.hwnd)
                        || (!posing.leaving(e.hwnd) && Self::placeholder_at(handle, e.rect));
                    if placeholder {
                        self.placeholders.insert(e.hwnd);
                    }
                    self.thumbs.push(Thumb {
                        src: e.hwnd,
                        handle,
                        rect: e.rect,
                        placeholder,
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
        // Entries that were refused leave the lists different lengths; update by window. A
        // thumbnail is told something only when the layout it results in changed.
        for i in 0..self.thumbs.len() {
            let src = self.thumbs[i].src;
            let Some(e) = entries.iter().find(|e| e.hwnd == src) else {
                continue;
            };
            let leaving = posing.leaving(src);
            let (shadows, t) = (self.shadows, &mut self.thumbs[i]);
            t.rect = e.rect;
            if !leaving {
                t.opacity = layered_opacity(src);
                t.margin = window_margin(src, shadows);
                t.dpi_scale = dpi_scale(src);
                t.animated = animates(src);
            }
            t.pose = posing.pose(src);
            self.lay_out(i);
        }
        // Windows that left the list are forgotten (their handle may be reused).
        self.placeholders
            .retain(|h| entries.iter().any(|e| e.hwnd == *h));
        registered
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
        }
        true
    }

    /// Unregisters every thumbnail (DWM then has nothing to update for the mirror).
    pub fn clear(&mut self) {
        for t in self.thumbs.drain(..) {
            // SAFETY: the handle was registered by this set and is unregistered once.
            let _ = unsafe { DwmUnregisterThumbnail(t.handle) };
        }
    }
}

impl Drop for ThumbSet {
    fn drop(&mut self) {
        self.clear();
    }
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
    fn an_empty_set_has_nothing_and_remembers_its_region() {
        let mut set = ThumbSet::new(1, region(), true);
        assert!(!set.contains(1) && set.is_empty());
        assert_eq!(set.region(), region());
        let moved = Region { x: 7, ..region() };
        set.set_region(moved);
        assert_eq!(set.region(), moved);
        assert!(!set.move_window(1, r(0, 0, 1, 1)));
        assert!(!set.remove(1) && set.info(1).is_none());
        // Applying the empty list registers nothing and needs no window.
        assert_eq!(set.apply(&[], &Posing::none()), 0);
        assert_eq!(set.update_poses(&Posing::none()), 0);
        set.clear();
    }

    #[test]
    fn a_posed_window_keeps_its_source_and_scales_its_destination_about_the_anchor() {
        let m = Margin {
            left: 48,
            top: 40,
            right: 48,
            bottom: 88,
        };
        let window = r(200, 100, 400, 300);
        let (src, plain) = layout_thumbnail(window, m, region()).unwrap();
        // The identity pose is the plain layout.
        let identity = Pose::scaled(1.0, (250.0, 120.0), 1.0);
        assert_eq!(
            layout_posed(window, m, region(), Some(&identity)),
            Some((src, plain))
        );
        assert_eq!(layout_posed(window, m, region(), None), Some((src, plain)));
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
        // A window that was raised under it (closing the foreground window activates the next
        // one): the common bottom ends before the leaving window, which would be unregistered and
        // registered again.
        assert!(drops_leaving(&[1, 2, 3], &[2, 1, 3], leaving));
        assert!(drops_leaving(&[1, 2, 3], &[1, 3], leaving));
        assert!(drops_leaving(&[1, 2, 3], &[], leaving));
        // Nothing leaving: any change is fine.
        assert!(!drops_leaving(&[1, 2, 3], &[2, 1], |_| false));
    }
}
